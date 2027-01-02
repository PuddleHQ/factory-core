//! Options that replace each other in any order beside launches, runs that end, die, hand
//! their work on, ask for another decision or find a duplicate, drops, new tasks, pull requests
//! that wait for a person, `core task unstick` and a hard STOP (flow 2 §7.1 and §7.2, flow 4
//! §2). A repair of a conflict goes on or ends with its pull request. A redesign gets an option
//! and then another one. Somebody opens a closed pull request again, or deletes one. A model
//! says after each event how every row stands, what it waits for, what it ran with, whether
//! `core task drop` takes it, and which alerts stand. It is written from the tables of the
//! flows and knows neither the state nor the rules.
//!
//! On some boards the rows have goals, and a person withdraws one now and then.
//!
//! Not in here: the answer to a question of a run, holds, reviews, red checks, the merge
//! queue, goals of a later milestone, `ended` edges, which no rule makes yet, and the
//! investigator who asks for a redesign.
//!
//! The model knows each piece of work that somebody or an option in force wants, over all
//! rows that had it. After each event exactly one row holds such a piece, unless a person
//! dropped it. In the end each run and each pull request ends, everything stops, and no row
//! waits without a reason that a person can see and end.
//!
//! It also knows whose work is on the integration branch. A row that undoes an option takes
//! back what it found there at its start. When that row is undone itself, the work is back.
//! Such work never stays without a task that is to undo it or an alert. No row that needs a
//! decision starts while work for an older option of it is there, unless a person starts it
//! with `core task unstick`, or the row undoes an option and the task that would take that
//! work back waits for it.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::goals::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};

/// A ruling: the place of its decision among those of the walk, and its number.
type Ruled = (usize, u32);
type Named = BTreeSet<Ruled>;

/// What each row waits for that has not started.
type Waits = BTreeMap<u64, BTreeSet<u64>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Waits,
    Runs,
    /// A decision asks how its work goes on.
    WaitsForItsRedesign,
    /// Its run is over. Its pull request has a check that somebody stopped and waits for a
    /// person, or it has none, as [`Without`] says.
    IsStuck,
    Done,
    HandedTo(u64),
    DuplicateOf(u64),
    DroppedByAPerson,
    Replaced,
    /// It ended with its goal.
    Withdrawn,
    /// A repair that pushed, and waits for the merge.
    Rests,
    /// A repair whose pull request was closed.
    LostItsPullRequest,
}

/// What a stuck row without an open pull request waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Without {
    Nothing,
    /// The core still opens one.
    Opening,
    /// The core gave up opening one.
    GivenUp,
    /// Somebody merged it into another branch.
    MergedElsewhere,
}

/// What a run asks at its end: something new, which nobody answers, or a known decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    New,
    Known(usize),
}

/// How a pull request ends on GitHub.
#[derive(Debug, Clone, Copy)]
enum End {
    Merged,
    MergedElsewhere,
    Closed,
}

#[derive(Debug, Clone)]
struct Row {
    how: How,
    goal: Option<u64>,
    /// The criteria of its goal that it builds.
    covers: BTreeSet<u64>,
    made_for: Named,
    ran_with: Named,
    needs: BTreeSet<usize>,
    /// It also needs a decision that nobody answers.
    waits_for_ever: bool,
    edges: BTreeSet<u64>,
    is_follow_up: bool,
    deaths: u32,
    pr: Option<u64>,
    without: Without,
    /// An `unstick` of it waits for the end of the STOP.
    is_unstuck: bool,
    /// The first row that had the work of this one.
    piece: u64,
    split_from: Option<u64>,
    copy: Option<u64>,
    /// The row whose pull request this one repairs.
    repairs: Option<u64>,
    /// The decision that redesigns it.
    redesign: Option<usize>,
    /// The pull request that was closed last, if nobody opened it again.
    closed: Option<u64>,
    /// One that somebody opened again after a close.
    reopened: Option<Reopened>,
}

/// The row does not link it any more.
#[derive(Debug, Clone, Copy)]
struct Reopened {
    number: u64,
    /// The core asked for its close.
    is_to_close: bool,
}

impl Row {
    /// A row with a piece of work of its own.
    fn new(piece: u64, made_for: Named, needs: BTreeSet<usize>, edges: BTreeSet<u64>) -> Self {
        Self {
            how: How::Waits,
            goal: None,
            covers: BTreeSet::new(),
            made_for,
            ran_with: Named::new(),
            needs,
            waits_for_ever: false,
            edges,
            is_follow_up: false,
            deaths: 0,
            pr: None,
            without: Without::Nothing,
            is_unstuck: false,
            piece,
            split_from: None,
            copy: None,
            repairs: None,
            redesign: None,
            closed: None,
            reopened: None,
        }
    }

    fn has_ended(&self) -> bool {
        !matches!(
            self.how,
            How::Waits | How::Runs | How::WaitsForItsRedesign | How::IsStuck | How::Rests
        )
    }

    fn is_unstarted(&self) -> bool {
        matches!(self.how, How::Waits | How::WaitsForItsRedesign)
    }

    /// The core closes the pull request of a row that ended, and GitHub has not yet.
    fn has_open_pr(&self) -> bool {
        self.pr.is_some() || self.reopened.is_some()
    }

    fn open_prs(&self) -> impl Iterator<Item = u64> {
        let reopened = self.reopened.map(|it| it.number);
        self.pr.into_iter().chain(reopened)
    }
}

/// Who has a piece of work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// By a row, or it is on the integration branch to stay.
    Held,
    /// Somebody wants it, and nobody has it.
    Missing,
    /// A person dropped it, or withdrew its goal.
    GivenUp,
    /// Only an old option asked for it.
    Unwanted,
}

/// The rulings of one decision: the rows that carry each out, and the count of the rows in
/// the plan to undo it.
#[derive(Debug, Default)]
struct Known {
    id: String,
    /// The row that it redesigns.
    about: Option<u64>,
    rulings: Vec<Vec<u64>>,
    plans: Vec<u64>,
    is_closed: bool,
    /// No default applies to it, and it stays open when its row ends with an option.
    is_for_a_person: bool,
}

impl Known {
    fn current(&self) -> u32 {
        u32::try_from(self.rulings.len()).unwrap()
    }
}

/// The work of a row on the integration branch.
#[derive(Debug, Default)]
struct Work {
    /// A run that ends without a pull request leaves nothing there.
    has_merged: bool,
    /// The options that no row was still to undo when it came. An alert says so.
    late_for: Named,
    /// The rows that took it back, all of them together.
    taken_back: Vec<BTreeSet<u64>>,
}

const GONE: &str = "Could not resolve to a PullRequest";

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

fn remove_dep(n: u64, dep: u64) -> EventBody {
    EventBody::TaskDepChanged(TaskDepChanged {
        task_id: TaskId(n),
        dep: TaskId(dep),
        to: vec![],
        cause: DepCause::Removed,
    })
}

/// `from`, and every row that `next` leads to.
fn reach<S: Borrow<BTreeSet<u64>>>(from: u64, next: impl Fn(&u64) -> Option<S>) -> BTreeSet<u64> {
    let mut found = BTreeSet::from([from]);
    let mut open = vec![from];
    while let Some(at) = open.pop() {
        let Some(ahead) = next(&at) else {
            continue;
        };
        open.extend(ahead.borrow().iter().filter(|to| found.insert(**to)));
    }
    found
}

/// The tasks that a sentence of an alert names after these words.
fn named_after(detail: &str, words: &str) -> BTreeSet<u64> {
    let after = detail.split_once(words).map_or("", |(_, after)| after);
    let sentence = after.split(". ").next().unwrap();
    let named = sentence.split("T-").skip(1);
    let numbers = named.map(|it| it.split(|c: char| !c.is_ascii_digit()).next().unwrap());
    numbers.map(|number| number.parse().unwrap()).collect()
}

struct Walk {
    sim: Sim,
    dice: Dice,
    /// Whether the undos of this board often need another decision.
    is_for_rings: bool,
    /// Whether a person often drops a row of it after a merge.
    is_for_drops: bool,
    /// The two goals that a new row can have, on a board with goals.
    goals: Vec<u64>,
    withdrawn: BTreeSet<u64>,
    /// Three are about no task. Each of the others redesigns one.
    decisions: Vec<Known>,
    rows: BTreeMap<u64, Row>,
    /// The follow-ups that ended with their option.
    told: BTreeSet<u64>,
    is_stopped: bool,
    prs: u64,
    /// The rows that undo each option: those that were made for that, and every one that went
    /// on with their work, in the order in which they came.
    undos: BTreeMap<Ruled, Vec<u64>>,
    /// The rows that a person dropped with such an undo, and who had the rest of it then.
    not_undone: BTreeMap<u64, BTreeSet<u64>>,
    /// The pull requests for an old option that merged when no row was still to undo it. An
    /// alert names the rows that had started with that decision, and those that are still to
    /// undo another option of the same work.
    merged_late: BTreeMap<u64, (BTreeSet<u64>, BTreeSet<u64>)>,
    /// The rows whose end left the work of these duplicates to nobody.
    lost: BTreeMap<u64, BTreeSet<u64>>,
    /// While an option replaces another one: the rows whose work was on the branch to stay, and
    /// goes away now.
    taken: BTreeSet<u64>,
    /// The rows whose work came to the integration branch.
    branch: BTreeMap<u64, Work>,
    /// The work for an old option that was there when a row started or came to undo that one.
    found: BTreeMap<u64, BTreeSet<u64>>,
    /// The pull requests that no poll can read any more.
    unread: BTreeSet<u64>,
    /// Those of them that never come back.
    deleted: BTreeSet<u64>,
    /// The heads that repairs pushed, by pull request.
    pushed: BTreeMap<u64, String>,
    /// The pull requests with the heads that a repair was for.
    repaired: BTreeSet<(u64, String)>,
    conflicts: BTreeSet<u64>,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut sim = Sim::ready();
        let mut host = registration("h1", 40_000, &[]);
        host.resources.ram_mb = 100_000_000;
        host.runtimes = vec![runtime(true, 1_000)];
        sim.input(EventBody::HostRegistered(host));
        let mut goals = Vec::new();
        if (GOALS_FROM..DROPS_FROM).contains(&seed) {
            sim.input(EventBody::MilestoneCreated(milestone(1, None)));
            for n in 1..=2 {
                sim.input(EventBody::GoalCreated(goal(n, 1, &["it works", "fast"])));
            }
            goals = vec![1, 2];
        }
        let mut decisions = Vec::new();
        for id in ["D-1", "D-2", "D-3"] {
            sim.input(EventBody::DecisionRaised(DecisionRaised {
                subject: None,
                raised_by: None,
                ..question(id)
            }));
            decisions.push(Known {
                id: id.into(),
                ..Known::default()
            });
        }
        Self {
            sim,
            dice: Dice(seed),
            // Half of the boards with goals or drops are for rings too.
            is_for_rings: seed >= RINGS_FROM && (seed < GOALS_FROM || seed.is_multiple_of(2)),
            is_for_drops: seed >= DROPS_FROM,
            goals,
            withdrawn: BTreeSet::new(),
            decisions,
            rows: BTreeMap::new(),
            told: BTreeSet::new(),
            undos: BTreeMap::new(),
            not_undone: BTreeMap::new(),
            merged_late: BTreeMap::new(),
            lost: BTreeMap::new(),
            taken: BTreeSet::new(),
            branch: BTreeMap::new(),
            found: BTreeMap::new(),
            is_stopped: false,
            prs: 100,
            unread: BTreeSet::new(),
            deleted: BTreeSet::new(),
            pushed: BTreeMap::new(),
            repaired: BTreeSet::new(),
            conflicts: BTreeSet::new(),
            reached: BTreeSet::new(),
        }
    }

    fn is_one_in(&mut self, n: u64) -> bool {
        self.dice.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        let count = u64::try_from(from.len()).unwrap();
        let at = (count > 0).then(|| self.dice.below(count))?;
        Some(from[usize::try_from(at).unwrap()])
    }

    fn next_row(&self) -> u64 {
        u64::try_from(self.rows.len()).unwrap() + 1
    }

    fn rows_that(&self, how: impl Fn(How) -> bool) -> Vec<u64> {
        let rows = self.rows.iter().filter(|(_, row)| how(row.how));
        rows.map(|(n, _)| *n).collect()
    }

    // ---------- the model ----------

    /// The decisions of which another option replaced the one that the row follows.
    fn old_in(&self, row: &Row) -> BTreeSet<usize> {
        // A repair follows its pull request.
        if row.repairs.is_some() {
            return BTreeSet::new();
        }
        let named = row.made_for.union(&row.ran_with);
        let old = named.filter(|(at, no)| *no < self.decisions[*at].current());
        old.map(|(at, _)| *at).collect()
    }

    fn is_old(&self, n: u64) -> bool {
        !self.old_in(&self.rows[&n]).is_empty()
    }

    fn is_of_a_withdrawn_goal(&self, n: u64) -> bool {
        let row = &self.rows[&n];
        let goal = row.goal.filter(|_| row.repairs.is_none());
        goal.is_some_and(|goal| self.withdrawn.contains(&goal))
    }

    /// The option that applies now has the work, or nobody wants it. A run goes on to its end.
    fn never_starts(&self, n: u64) -> bool {
        self.is_old(n) || self.is_of_a_withdrawn_goal(n)
    }

    /// The goal of a row that goes on with work of `n`.
    fn goal_after(&self, n: u64) -> Option<u64> {
        let goal = self.rows[&n].goal;
        goal.filter(|goal| !self.withdrawn.contains(goal))
    }

    /// The row that `n` names for its work. After a redesign it is the first one of the first
    /// option.
    fn named_by(&self, n: u64) -> Option<u64> {
        match self.rows[&n].how {
            How::HandedTo(to) | How::DuplicateOf(to) => Some(to),
            How::Waits
            | How::Runs
            | How::WaitsForItsRedesign
            | How::IsStuck
            | How::Done
            | How::DroppedByAPerson
            | How::Replaced
            | How::Withdrawn
            | How::Rests
            | How::LostItsPullRequest => None,
        }
    }

    /// The rows that have the work of `n` now, by the word of `n`.
    fn left_to(&self, n: u64) -> Option<BTreeSet<u64>> {
        let first = self.named_by(n)?;
        let redesign = self.rows[&n].redesign;
        let current = redesign.and_then(|at| self.decisions[at].rulings.last());
        Some(current.map_or_else(|| [first].into(), |rows| rows.iter().copied().collect()))
    }

    fn repairs_of(&self, n: u64) -> Vec<How> {
        let rows = self.rows.values().filter(|row| row.repairs == Some(n));
        rows.map(|row| row.how).collect()
    }

    fn is_under_repair(&self, n: u64) -> bool {
        self.repairs_of(n).contains(&How::Runs)
    }

    fn waits_for_a_repair(&self, n: u64) -> bool {
        self.repairs_of(n).contains(&How::Waits)
    }

    /// The repairs of a pull request that do not run end in this way.
    fn end_the_repairs_of(&mut self, n: u64, waiting: How, resting: How) {
        for row in self.rows.values_mut().filter(|row| row.repairs == Some(n)) {
            if row.how == How::Waits {
                row.how = waiting;
            } else if row.how == How::Rests {
                row.how = resting;
            }
        }
    }

    /// The rows that `n` left its work to. A copy of `n` itself is not one of them.
    fn went_to(&self, n: u64) -> BTreeSet<u64> {
        let mut found = BTreeSet::new();
        let mut open: Vec<u64> = self.left_to(n).into_iter().flatten().collect();
        while let Some(to) = open.pop() {
            if found.insert(to) {
                let copy = self.rows[&to].copy.map(|copy| [copy].into());
                open.extend(copy.or_else(|| self.left_to(to)).into_iter().flatten());
            }
        }
        found
    }

    /// Where an edge to `n` goes, by the first line of the table that fits. `None` when it
    /// stays.
    fn goes_to(&self, n: u64) -> Option<BTreeSet<u64>> {
        let row = &self.rows[&n];
        if let Some(copy) = row.copy {
            return Some([copy].into());
        }
        let old = self.old_in(row);
        if let Some(to) = self.left_to(n) {
            return Some(to);
        }
        if old.is_empty() {
            return None;
        }
        let mut origin = row.split_from;
        let mut copy = None;
        while let Some(from) = origin.filter(|_| copy.is_none()) {
            copy = self.rows[&from].copy;
            origin = self.rows[&from].split_from;
        }
        let mut new: BTreeSet<u64> = copy.into_iter().collect();
        if copy.is_none() {
            let current = old.iter().map(|at| self.decisions[*at].rulings.last());
            new.extend(current.flatten().flatten());
        }
        let copied = self.rows.iter().filter_map(|(of, it)| Some((of, it.copy?)));
        let here = copied.filter(|(of, _)| self.went_to(**of).contains(&n));
        new.extend(here.map(|(_, copy)| copy));
        (!new.is_empty()).then_some(new)
    }

    fn is_met(&self, n: u64) -> bool {
        self.rows[&n].how == How::Done && !self.is_old(n)
    }

    /// The option that the row undoes.
    fn undoes(&self, n: u64) -> Option<Ruled> {
        let mut undos = self.undos.iter();
        let (ruling, _) = undos.find(|(_, rows)| rows.contains(&n))?;
        Some(*ruling)
    }

    fn is_an_undo(&self, n: u64) -> bool {
        self.undoes(n).is_some()
    }

    /// `n` goes on with the work of `from`, and undoes what that one did.
    fn hand_the_undo_on(&mut self, from: u64, n: u64) {
        if let Some(ruling) = self.undoes(from) {
            self.undos.get_mut(&ruling).unwrap().push(n);
        }
    }

    /// The rows of an option that did not end, or with an open pull request that a poll can
    /// read.
    fn at_work_for(&self, ruling: Ruled) -> BTreeSet<u64> {
        let rows = self.rows.iter().filter(|(_, row)| row.repairs.is_none());
        let rows = rows
            .filter(|(_, row)| row.made_for.contains(&ruling) || row.ran_with.contains(&ruling));
        let at_work = rows.filter(|(_, row)| {
            !row.has_ended() || row.open_prs().any(|it| !self.unread.contains(&it))
        });
        at_work.map(|(n, _)| *n).collect()
    }

    /// The rows that come before the row by the rules 1 to 3.
    fn must_follow(&self, n: u64) -> BTreeSet<u64> {
        let row = &self.rows[&n];
        let edges = row.edges.iter().copied();
        let mut found: BTreeSet<u64> = edges.filter(|dep| !self.is_met(*dep)).collect();
        if row.repairs.is_some() || self.never_starts(n) {
            return found;
        }
        let mine = self.undoes(n);
        for (ruling, undo) in &self.undos {
            if row.needs.contains(&ruling.0) && Some(*ruling) != mine {
                found.extend(undo.iter().filter(|n| !self.rows[n].has_ended()));
            }
        }
        found.extend(mine.into_iter().flat_map(|it| self.at_work_for(it)));
        found
    }

    /// What each row waits for. Rule 4 opens the rings one after the other, from the oldest
    /// undo to the newest.
    fn waits(&self) -> Waits {
        let unstarted = self.rows.iter().filter(|(_, row)| row.is_unstarted());
        let mut waits: Waits = unstarted.map(|(n, _)| (*n, self.must_follow(*n))).collect();
        let mut undos: Vec<&Vec<u64>> = self.undos.values().collect();
        undos.sort_by_key(|undo| undo[0]);
        for (at, undo) in undos.iter().enumerate() {
            let newer: BTreeSet<u64> = undos[at + 1..]
                .iter()
                .flat_map(|it| it.iter())
                .copied()
                .collect();
            let next = |n: u64| waits.get(&n).into_iter().flatten().map(move |to| (n, *to));
            let of_it = undo.iter().flat_map(|n| next(*n));
            let of_it = of_it.filter(|(_, to)| !undo.contains(to));
            let round = of_it.filter(|(n, to)| {
                let over = |n: &u64| (!newer.contains(n)).then(|| waits.get(n)).flatten();
                reach(*to, over).contains(n)
            });
            let round: Vec<(u64, u64)> = round.collect();
            for (n, to) in round {
                waits.get_mut(&n).unwrap().remove(&to);
            }
        }
        waits
    }

    /// `n`, and every row that it waits for by its edges or can come to wait for.
    fn waits_for(&self, n: u64) -> BTreeSet<u64> {
        let edges = |n: &u64| {
            let row = &self.rows[n];
            (!row.has_ended()).then_some(&row.edges)
        };
        reach(n, edges)
    }

    /// A repair does no work of its own.
    fn pieces(&self) -> BTreeSet<u64> {
        let rows = self.rows.values().filter(|row| row.repairs.is_none());
        rows.map(|row| row.piece).collect()
    }

    fn fate(&self, piece: u64) -> Fate {
        let start = self.start_of(piece);
        let rows = || {
            let rows = self.rows.range(start..);
            rows.filter(|(_, row)| row.piece == piece)
        };
        let is_dropped = |row: &Row| matches!(row.how, How::DroppedByAPerson | How::Withdrawn);
        // What a person gave up is only what had not merged.
        let is_taken = self.taken_of(piece).is_some();
        if rows().any(|(n, row)| is_dropped(row) && !self.stays(*n) && !is_taken) {
            return Fate::GivenUp;
        }
        let holds = |(n, row): &(&u64, &Row)| {
            let has_it = !row.has_ended() || row.how == How::Done;
            has_it && !self.is_old(**n) || is_dropped(row) && self.stays(**n)
        };
        let of: Vec<Fate> = rows()
            .filter_map(|(n, row)| {
                if let How::DuplicateOf(of) = row.how {
                    // What it did itself is there when a person drops the other one.
                    let of = self.fate(self.rows[&of].piece);
                    if of == Fate::GivenUp && self.stays(*n) {
                        return Some(Fate::Held);
                    }
                    return (of != Fate::GivenUp || !is_taken).then_some(of);
                }
                let at = row
                    .redesign
                    .filter(|_| matches!(row.how, How::HandedTo(_)))?;
                // The rows of the option do that work, as pieces of their own. They go with
                // the option that the row itself was made for, but not what one of them left
                // to a row that a person added.
                let rows = self.decisions[at].rulings.last()?.iter();
                let fates: Vec<Fate> = rows.map(|n| self.fate(self.rows[n].piece)).collect();
                if fates.iter().all(|fate| *fate == Fate::GivenUp) {
                    return (!is_taken).then_some(Fate::GivenUp);
                }
                let is_new = !self.is_made_for_an_old_option(row);
                (is_new || !fates.contains(&Fate::Unwanted)).then_some(Fate::Held)
            })
            .filter(|fate| *fate != Fate::Unwanted)
            .collect();
        let holders = rows().filter(holds).count();
        assert!(holders + of.len() < 2, "piece {piece}: {holders}, {of:?}");
        if holders == 1 {
            return Fate::Held;
        }
        match of[..] {
            // It gets a copy, which holds this one too.
            [Fate::Missing] => Fate::Held,
            [fate] => fate,
            _ if self.is_made_for_an_old_option(&self.rows[&piece]) => Fate::Unwanted,
            _ => Fate::Missing,
        }
    }

    fn is_made_for_an_old_option(&self, row: &Row) -> bool {
        let mut made_for = row.made_for.iter();
        made_for.any(|(at, no)| *no < self.decisions[*at].current())
    }

    /// `n` and every row that its work went to.
    fn followed_by(&self, n: u64) -> BTreeSet<u64> {
        let mut found = BTreeSet::from([n]);
        let mut open = vec![n];
        while let Some(next) = open.pop() {
            let to = self.goes_to(next).unwrap_or_default();
            open.extend(to.into_iter().filter(|to| found.insert(*to)));
        }
        found
    }

    // ---------- the integration branch ----------

    fn is_on_the_branch(&self, n: u64) -> bool {
        let work = self.branch.get(&n);
        let is_out = |by: &BTreeSet<u64>| by.iter().all(|n| self.is_on_the_branch(*n));
        work.is_some_and(|work| !work.taken_back.iter().any(is_out))
    }

    /// The replaced options that the row was made for or ran with.
    fn old_rulings_of(&self, n: u64) -> Named {
        let row = &self.rows[&n];
        let named = row.made_for.union(&row.ran_with).copied();
        named
            .filter(|(at, no)| *no < self.decisions[*at].current())
            .collect()
    }

    /// Whether the work of the row is on the branch, and nobody takes it back: for each old
    /// option it came too late, or that option has nobody who undoes a part of it or did.
    fn stays(&self, n: u64) -> bool {
        self.is_on_the_branch(n)
            && self.branch[&n].has_merged
            && self.old_rulings_of(n).iter().all(|ruling| {
                let mut undo = self.undos.get(ruling).into_iter().flatten();
                self.branch[&n].late_for.contains(ruling) || !undo.any(|n| self.takes_part(*n))
            })
    }

    fn takes_part(&self, n: u64) -> bool {
        let row = &self.rows[&n];
        !row.has_ended() || row.how == How::Done || self.stays(n)
    }

    /// The rows that the work of `n` went to next: the copy of it or of the row that it went on
    /// from after a question, or those that it names.
    fn went_on_in(&self, n: u64) -> Option<BTreeSet<u64>> {
        let mut from = Some(n);
        while let Some(row) = from.map(|n| &self.rows[&n]) {
            if let Some(copy) = row.copy {
                return Some([copy].into());
            }
            from = row.split_from.filter(|_| !row.is_follow_up);
        }
        self.left_to(n)
    }

    /// The newest row of the piece whose work the replacement takes back, or the last copy
    /// when that is newer: it is to do that work too.
    fn taken_of(&self, piece: u64) -> Option<u64> {
        let of_it = |n: &&u64| self.rows[*n].piece == piece;
        let taken = self.taken.iter().filter(of_it).max().copied();
        taken.map(|n| n.max(self.start_of(piece)))
    }

    /// The last copy of the piece. It starts the work again, so the rows before it say nothing
    /// more, but for what they left in the product.
    fn start_of(&self, piece: u64) -> u64 {
        let of_it = self.rows.values().filter(|row| row.piece == piece);
        of_it.filter_map(|row| row.copy).max().unwrap_or(0)
    }

    /// The rows that undo the option now, or did it.
    fn has_the_undo(&self, ruling: Ruled) -> BTreeSet<u64> {
        let mut undo = self.is_with(ruling);
        undo.retain(|n| self.rows[n].how != How::DroppedByAPerson || self.stays(*n));
        undo
    }

    /// Whether the undo of the option still finds what comes to the branch now: each row that
    /// has a part of it comes there only after another run.
    fn is_undone_later(&self, ruling: Ruled) -> bool {
        let undo = self.has_the_undo(ruling);
        let comes_after_a_run = |n: &u64| {
            let row = &self.rows[n];
            let has_a_closed_one = row.closed.is_some() || row.reopened.is_some();
            // Somebody opens the last one again and merges it, and that ends the row.
            let ends_by_a_merge = row.how == How::WaitsForItsRedesign
                && row.without != Without::MergedElsewhere
                && has_a_closed_one;
            // The core still opens it after a retry, and then a merge ends the row.
            let can_open_one = matches!(row.without, Without::Opening | Without::GivenUp);
            row.is_unstarted() && row.pr.is_none() && !can_open_one && !ends_by_a_merge
        };
        !undo.is_empty() && undo.iter().all(comes_after_a_run)
    }

    /// Work of a replaced option stays on the branch only with an alert: on its pull request,
    /// or on a row that had to take it back.
    fn assert_what_stays_has_an_alert(&self, place: &str) {
        for ruling in self.replaced() {
            let undo = self.is_with(ruling);
            if undo.iter().any(|n| !self.rows[n].has_ended()) {
                continue;
            }
            for (n, work) in &self.branch {
                let row = &self.rows[n];
                let is_for_it = row.made_for.contains(&ruling) || row.ran_with.contains(&ruling);
                if !is_for_it || !work.has_merged || !self.is_on_the_branch(*n) {
                    continue;
                }
                let is_told = work.late_for.contains(&ruling)
                    || undo.iter().any(|n| self.not_undone.contains_key(n));
                assert!(is_told, "{place}: the work of T-{n} stays, for {ruling:?}");
            }
        }
    }

    fn land(&mut self, n: u64, number: Option<u64>) {
        let old = self.old_rulings_of(n).into_iter();
        let (to_come, late_for): (Named, Named) = old.partition(|it| self.is_undone_later(*it));
        if let Some(number) = number.filter(|_| !late_for.is_empty()) {
            let needs_one = |row: &Row| late_for.iter().any(|(at, _)| row.needs.contains(at));
            let mut started = self.rows_that(|how| matches!(how, How::Runs | How::IsStuck));
            started.retain(|n| needs_one(&self.rows[n]) && !self.never_starts(*n));
            started.retain(|n| self.rows[n].repairs.is_none());
            if !started.is_empty() {
                self.reached
                    .insert("work came too late, and a row ran that needs the decision");
            }
            if !to_come.is_empty() {
                self.reached
                    .insert("work came too late for one of its two options");
            }
            let undo = to_come.iter().flat_map(|it| self.has_the_undo(*it));
            let named = (started.into_iter().collect(), undo.collect());
            self.merged_late.insert(number, named);
        }
        let work = Work {
            has_merged: number.is_some(),
            late_for,
            ..Work::default()
        };
        self.branch.entry(n).or_insert(work);
    }

    /// Each option that another one replaced.
    fn replaced(&self) -> Vec<Ruled> {
        let decisions = self.decisions.iter().enumerate();
        let old = decisions.flat_map(|(at, it)| (1..it.current()).map(move |no| (at, no)));
        old.collect()
    }

    /// The rows that have the undo of the option now, or did it. One that went with an option
    /// has none of it: the copy of a row before it does all of that again.
    fn is_with(&self, ruling: Ruled) -> BTreeSet<u64> {
        let undo = self.undos.get(&ruling).into_iter().flatten();
        let went_on = |n: &u64| {
            let to = self.goes_to(*n);
            to.is_some_and(|to| to.iter().any(|to| self.undos[&ruling].contains(to)))
        };
        let undo = undo.filter(|n| self.rows[n].how != How::Replaced && !went_on(n));
        undo.copied().collect()
    }

    /// The work for the option that came to the branch, and not late.
    fn work_for(&self, ruling: Ruled) -> BTreeSet<u64> {
        let works = self.branch.iter();
        let works = works.filter(|(_, work)| !work.late_for.contains(&ruling));
        let works = works.filter(|(n, _)| {
            let row = &self.rows[*n];
            row.made_for.contains(&ruling) || row.ran_with.contains(&ruling)
        });
        works.map(|(n, _)| *n).collect()
    }

    fn stays_for(&self, ruling: Ruled) -> BTreeSet<u64> {
        let mut work = self.work_for(ruling);
        work.retain(|n| self.is_on_the_branch(*n));
        work
    }

    /// The work that the undo of the option takes back. What some of it had taken back would
    /// come to the branch again. That is part of it, for whatever replaced option it was.
    fn to_take_back(&self, ruling: Ruled) -> BTreeSet<u64> {
        let own = self.work_for(ruling);
        let replaced = self.replaced().into_iter();
        let mut all: BTreeSet<u64> = replaced.flat_map(|it| self.work_for(it)).collect();
        all.retain(|n| own.contains(n) || !self.is_on_the_branch(*n));
        let is_out = |by: &BTreeSet<u64>| by.iter().all(|n| self.is_on_the_branch(*n));
        let mut found = BTreeSet::new();
        loop {
            let is_there = |n: &u64| {
                let mut by = self.branch[n].taken_back.iter();
                by.all(|by| !is_out(by) || !by.is_disjoint(&found))
            };
            let more: BTreeSet<u64> = all.iter().copied().filter(is_there).collect();
            if more == found {
                return found;
            }
            found = more;
        }
    }

    /// An option is undone once each row with a part of that is on the branch. It takes the
    /// work back that all of them found.
    fn take_back(&mut self) {
        while let Some((of, by)) = self.next_to_take_back() {
            self.branch.get_mut(&of).unwrap().taken_back.push(by);
        }
    }

    fn next_to_take_back(&self) -> Option<(u64, BTreeSet<u64>)> {
        self.replaced().into_iter().find_map(|ruling| {
            let by = self.is_with(ruling);
            if by.is_empty() || !by.iter().all(|n| self.is_on_the_branch(*n)) {
                return None;
            }
            let there = self.branch.keys().filter(|n| self.is_on_the_branch(**n));
            let of = there.copied().find(|of| {
                let is_known = |n: &u64| self.found.get(n).is_some_and(|it| it.contains(of));
                by.iter().all(is_known)
            })?;
            Some((of, by))
        })
    }

    /// The row does not build on work for an older option. Only a person can have given the
    /// undo up, and an alert says so, or the row undoes an option itself and goes before these rows.
    fn assert_the_older_options_are_undone(&self, n: u64, goes_before: &BTreeSet<u64>) {
        let mine = self.undoes(n);
        assert!(goes_before.is_empty() || mine.is_some(), "T-{n}");
        for ruling in self.replaced() {
            if !self.rows[&n].needs.contains(&ruling.0) || mine == Some(ruling) {
                continue;
            }
            let mut by = self.is_with(ruling).into_iter();
            let work = self.stays_for(ruling);
            assert!(
                work.is_empty()
                    || by.any(|it| self.not_undone.contains_key(&it) || goes_before.contains(&it)),
                "T-{n} starts, and {work:?} is for {ruling:?}"
            );
        }
    }

    /// Work for an old option on the branch has a row that is still to undo it, or a person
    /// gave that up and knew it.
    fn assert_each_old_option_is_undone(&self, place: &str) {
        for ruling in self.replaced() {
            let work = self.stays_for(ruling);
            let mut by = self.is_with(ruling).into_iter();
            assert!(
                work.is_empty()
                    || by.any(|n| {
                        !self.rows[&n].has_ended() || self.not_undone.contains_key(&n)
                    }),
                "{place}: nobody undoes {work:?} for {ruling:?}, and no alert says so"
            );
        }
    }

    fn launch(&mut self, n: u64) {
        if self.rows[&n].repairs.is_none() {
            let mine = self.undoes(n);
            let found = mine.map(|ruling| self.to_take_back(ruling));
            if mine.is_some_and(|ruling| self.undos[&ruling][0] != n) {
                self.reached.insert("an option was undone by another row");
            }
            self.found.insert(n, found.unwrap_or_default());
            if self.rows[&n].needs.len() > 1 {
                self.reached.insert("a row with two decisions started");
            }
        }
        let current = |at: &usize| (*at, self.decisions[*at].current());
        let now: Named = self.rows[&n].needs.iter().map(current).collect();
        let row = self.rows.get_mut(&n).unwrap();
        row.ran_with.extend(now);
        row.how = How::Runs;
        row.without = Without::Nothing;
        if let Some(of) = row.repairs {
            let mut undo = self.undos.values().flatten();
            if undo.any(|n| self.rows[n].how == How::Waits && self.must_follow(*n).contains(&of)) {
                self.reached
                    .insert("a repair ran before the undo that waits for its pull request");
            }
            return;
        }
        if let Some(ruling) = self.undoes(n) {
            let with_it =
                |row: &&Row| row.made_for.contains(&ruling) || row.ran_with.contains(&ruling);
            let mut rows = self.rows.values().filter(with_it);
            if rows.any(Row::has_open_pr) {
                self.reached
                    .insert("an undo did not wait for a pull request out of sight");
            }
            self.reached.insert("an option was undone");
        }
    }

    /// Nobody does the work, and nothing changes that.
    fn is_lost(&self, n: u64) -> bool {
        let how = self.rows[&n].how;
        self.is_old(n) || matches!(how, How::DroppedByAPerson | How::Replaced | How::Withdrawn)
    }

    /// Moves every edge that goes to the same rows at once, from the first row on. No row
    /// comes to wait for one that waits for it.
    fn move_edges(&mut self) {
        loop {
            let mut moving = Vec::new();
            for (n, row) in self.rows.iter().filter(|(_, row)| row.is_unstarted()) {
                for dep in &row.edges {
                    if let Some(to) = self.goes_to(*dep) {
                        moving.push((*n, *dep, to));
                    }
                }
            }
            let Some((_, _, first)) = moving.first().cloned() else {
                return;
            };
            moving.retain(|(_, _, to)| *to == first);
            for (n, dep, mut to) in moving {
                if to.len() > 1 {
                    self.reached.insert("an edge went to several rows");
                }
                to.retain(|to| !self.waits_for(*to).contains(&n));
                let edges = &mut self.rows.get_mut(&n).unwrap().edges;
                edges.remove(&dep);
                edges.extend(to);
            }
        }
    }

    fn settle(&mut self) {
        self.take_back();
        let mut old: Vec<u64> = self.rows.keys().copied().collect();
        old.retain(|n| self.rows[n].is_unstarted() && self.never_starts(*n));
        for n in old {
            let given_up = self.given_up();
            let is_old = self.is_old(n);
            let is_withdrawn = self.is_of_a_withdrawn_goal(n);
            let row = &self.rows[&n];
            let mut made_for = row.made_for.iter();
            let is_of_the_option = made_for.any(|(at, no)| *no < self.decisions[*at].current());
            let has_an_alert = row.is_follow_up && (is_of_the_option || is_withdrawn);
            let row = self.rows.get_mut(&n).unwrap();
            row.how = if is_old {
                How::Replaced
            } else {
                self.reached.insert("a row ended with its goal");
                How::Withdrawn
            };
            // Nobody wants what somebody opened again.
            if let Some(reopened) = &mut row.reopened {
                reopened.is_to_close = true;
            }
            if has_an_alert {
                self.told.insert(n);
                self.reached.insert(if is_of_the_option {
                    "a follow-up ended with its option"
                } else {
                    "a follow-up ended with its goal"
                });
            }
            if let Some(ruling) = self.undoes(n) {
                self.note_what_is_not_undone(n, ruling);
            }
            self.note_the_lost_duplicates(n, &given_up);
        }
        for n in self.rows_that(|how| how == How::IsStuck) {
            if !self.rows[&n].is_unstuck || self.is_stopped && !self.never_starts(n) {
                continue;
            }
            self.rows.get_mut(&n).unwrap().is_unstuck = false;
            if self.never_starts(n) {
                self.reached
                    .insert("an unstick waited when its option was replaced");
            } else {
                self.rows.get_mut(&n).unwrap().deaths = 0;
                self.launch(n);
                self.reached.insert("an unstick started a run");
            }
        }
        self.move_edges();
        self.end_the_alerts_on_lost_duplicates();
        let mut waits = self.waits();
        self.note_the_waits(&waits);
        for n in self.rows_that(|how| how == How::Waits) {
            let row = &self.rows[&n];
            // A decision with no ruling yet is in force for nobody.
            let mut needs = row.needs.iter();
            if self.is_stopped
                || row.waits_for_ever
                || needs.any(|at| self.decisions[*at].current() == 0)
                || !waits[&n].is_empty()
            {
                continue;
            }
            let owner = row.repairs.map(|of| &self.rows[&of]);
            if owner.is_some_and(|owner| self.is_out_of_sight(owner)) {
                self.reached
                    .insert("a repair waited for a poll that reads its pull request");
                continue;
            }
            if row.repairs.is_none() {
                let goes_before = self.must_follow(n);
                self.assert_the_older_options_are_undone(n, &goes_before);
                self.note_the_ring(n, &goes_before);
            }
            self.launch(n);
            waits = self.waits();
        }
    }

    fn note_the_waits(&mut self, waits: &Waits) {
        let undo: BTreeSet<u64> = self.undos.values().flatten().copied().collect();
        for (n, ahead) in waits {
            if !undo.contains(n) {
                if !ahead.is_disjoint(&undo) {
                    self.reached.insert("a row waited for an undo");
                }
                continue;
            }
            for of in ahead.iter().map(|it| &self.rows[it]) {
                if of.has_ended() && of.reopened.is_some() {
                    self.reached
                        .insert("an undo waited for a pull request that somebody opened again");
                }
            }
            let ruling = self.undoes(*n).unwrap();
            if !ahead.is_disjoint(&self.at_work_for(ruling)) {
                self.reached.insert("an undo waited for the old option");
            }
        }
    }

    /// The row starts, and these wait for it although it has to follow them.
    fn note_the_ring(&mut self, n: u64, goes_before: &BTreeSet<u64>) {
        if goes_before.is_empty() {
            return;
        }
        let edges = &self.rows[&n].edges;
        self.reached
            .insert(if goes_before.iter().any(|it| edges.contains(it)) {
                "an undo went before its dep"
            } else {
                "an undo went before another one that waits for it"
            });
        let all = |n: &u64| self.rows[n].is_unstarted().then(|| self.must_follow(*n));
        let behind = goes_before
            .iter()
            .filter(|it| reach(**it, all).contains(&n));
        // Those that wait for the row itself make a ring of two.
        let mut far = behind.filter(|it| !self.must_follow(**it).contains(&n));
        if far.next().is_some() {
            self.reached.insert("a ring of three or more was opened");
        }
    }

    /// The new option gets its rows after those that undo the old one, and before the copies.
    fn replace(&mut self, at: usize, made: &[Option<u64>]) {
        let known = &self.decisions[at];
        let old = (at, known.current());
        let mut taken: BTreeSet<u64> = self.branch.keys().copied().collect();
        taken.retain(|n| self.stays(*n));
        taken.retain(|n| {
            let row = &self.rows[n];
            row.repairs.is_none() && (row.made_for.contains(&old) || row.ran_with.contains(&old))
        });
        // A repair follows its pull request, whatever it ran with.
        let ran = |row: &Row| row.ran_with.contains(&old) && row.repairs.is_none();
        let undo = if self.rows.values().any(ran) {
            known.plans[known.rulings.len() - 1].max(1)
        } else {
            0
        };
        for place in 0..undo {
            let n = self.next_row();
            let edges = (place == 1).then_some(n - 1).into_iter();
            let row = Row::new(n, Named::new(), BTreeSet::new(), edges.collect());
            self.rows.insert(n, row);
            self.undos.entry(old).or_default().push(n);
        }
        self.carry(at, made);

        let given_up = self.given_up();
        self.taken = taken;
        let missing = self.pieces().into_iter();
        let missing = missing.filter(|piece| self.fate(*piece) == Fate::Missing);
        let last_of = |piece: u64| {
            let end = self.taken_of(piece).filter(|_| given_up.contains(&piece));
            let rows = self.rows.range(..=end.unwrap_or(u64::MAX));
            let rows = rows.filter(|(_, row)| row.piece == piece);
            let mut rows = rows.filter(|(_, row)| !self.is_made_for_an_old_option(row));
            *rows.next_back().unwrap().0
        };
        let again: BTreeSet<u64> = missing.map(last_of).collect();
        for of in again {
            let n = self.next_row();
            let goal = self.goal_after(of);
            if self.is_of_a_withdrawn_goal(of) {
                self.reached
                    .insert("work of a withdrawn goal was copied as maintenance");
            }
            if given_up.contains(&self.rows[&of].piece) {
                self.reached
                    .insert("work that merged was copied although a person gave up the rest");
            }
            let row = self.rows.get_mut(&of).unwrap();
            assert_eq!(row.copy.replace(n), None, "T-{of}");
            let row = row.clone();
            let mut copy = Row {
                waits_for_ever: row.waits_for_ever,
                is_follow_up: row.is_follow_up,
                split_from: row.split_from,
                goal,
                covers: goal.map_or_else(BTreeSet::new, |_| row.covers.clone()),
                ..Row::new(row.piece, row.made_for, row.needs, row.edges)
            };
            copy.needs.insert(at);
            if !copy.covers.is_empty() {
                self.reached.insert("a copy covered what its original did");
            }
            self.rows.insert(n, copy);
            self.hand_the_undo_on(of, n);
            self.reached.insert("a row was copied");
            if matches!(row.how, How::DuplicateOf(_)) {
                self.reached.insert("a duplicate was copied");
            }
            if self.rows.values().any(|row| row.copy == Some(of)) {
                self.reached.insert("a copy was copied");
            }
        }
        self.taken.clear();

        let mut back: Vec<u64> = self.not_undone.keys().copied().collect();
        back.retain(|n| self.has_left_its_undo(*n));
        for n in back {
            self.not_undone.remove(&n);
            self.reached
                .insert("another option brought the undo of a dropped row back");
        }
    }

    /// Whether a row that the work of `n` went to has its undo.
    fn has_left_its_undo(&self, n: u64) -> bool {
        let undo = self.undoes(n).map(|ruling| &self.undos[&ruling]);
        let to = self.goes_to(n).unwrap_or_default();
        undo.is_some_and(|undo| undo.iter().any(|it| to.contains(it)))
    }

    /// The pieces that nobody does, and that a person gave up.
    fn given_up(&self) -> BTreeSet<u64> {
        let mut pieces = self.pieces();
        pieces.retain(|piece| self.fate(*piece) == Fate::GivenUp);
        pieces
    }

    /// The duplicates whose work nobody does since `gone` ended. An alert names them. Whoever
    /// drops a row that goes on with one of them knows its work, and nobody misses the work of
    /// one that nobody asks for.
    fn note_the_lost_duplicates(&mut self, gone: u64, before: &BTreeSet<u64>) {
        let mut pieces = self.given_up();
        pieces.retain(|piece| !before.contains(piece));
        let own = self.rows[&gone].piece;
        let lost = self.rows.iter().filter(|(n, row)| {
            matches!(row.how, How::DuplicateOf(_))
                && pieces.contains(&row.piece)
                && (**n == gone || row.piece != own)
                && !self.is_made_for_an_old_option(row)
                && !self.is_of_a_withdrawn_goal(**n)
        });
        let lost: BTreeSet<u64> = lost.map(|(n, _)| *n).collect();
        if lost.is_empty() {
            return;
        }
        self.reached.insert(if self.is_an_undo(gone) {
            "a duplicate of an undo lost its work"
        } else if self.rows.values().any(|row| row.copy == Some(gone)) {
            "a duplicate lost its work with a copy"
        } else {
            "a duplicate lost its work"
        });
        self.lost.insert(gone, lost);
    }

    /// The merge of a pull request that had the work ends such an alert, but not that on an
    /// option which nobody undoes.
    fn end_the_alerts_on_lost_duplicates(&mut self) {
        let has_merged = |gone: &u64| {
            let mut had_it = reach(*gone, |n| self.goes_to(*n)).into_iter();
            had_it.any(|n| self.rows[&n].has_ended() && self.stays(n) && !self.is_done(n))
        };
        let mut over: Vec<u64> = self.lost.keys().copied().collect();
        over.retain(|gone| !self.not_undone.contains_key(gone) && has_merged(gone));
        for gone in over {
            self.lost.remove(&gone);
            self.reached
                .insert("the work of a lost duplicate merged after all");
        }
    }

    fn is_done(&self, n: u64) -> bool {
        matches!(self.rows[&n].how, How::Done | How::HandedTo(_))
    }

    /// The rows of a redesign go on with what its row was made for, what it needs and what it
    /// covers, in the goal of that row. Any other one is of the goal that the option names.
    fn carry(&mut self, at: usize, named: &[Option<u64>]) {
        self.decisions[at].rulings.push(Vec::new());
        let known = &self.decisions[at];
        let mut made_for = Named::from([(at, known.current())]);
        let mut needs = BTreeSet::from([at]);
        let about = known.about;
        if let Some(about) = about {
            let in_force = |(at, no): &&Ruled| *no == self.decisions[*at].current();
            made_for.extend(self.rows[&about].made_for.iter().filter(in_force));
            needs.extend(&self.rows[&about].needs);
        }
        let of_the_row =
            about.map(|about| (self.goal_after(about), self.rows[&about].covers.clone()));
        // The option that applies now has the work of such a row, and its undo.
        let about = about.filter(|about| self.rows[about].how != How::Replaced);
        let first = self.next_row();
        for (place, named) in named.iter().enumerate() {
            let n = self.next_row();
            let edges = (place == 1).then_some(n - 1).into_iter();
            let (goal, covers) = of_the_row.clone().unwrap_or_else(|| {
                let open = named.filter(|goal| !self.withdrawn.contains(goal));
                self.reached.extend(match (named, open) {
                    (_, Some(_)) => Some("an option named the goal of its row"),
                    (Some(_), None) => Some("an option named a goal that was withdrawn"),
                    (None, None) => None,
                });
                (open, BTreeSet::new())
            });
            let row = Row {
                goal,
                covers: goal.map_or_else(BTreeSet::new, |_| covers),
                ..Row::new(n, made_for.clone(), needs.clone(), edges.collect())
            };
            self.rows.insert(n, row);
            self.decisions[at].rulings.last_mut().unwrap().push(n);
            if let Some(about) = about {
                self.hand_the_undo_on(about, n);
            }
        }
        let Some(row) = about.and_then(|about| self.rows.get_mut(&about)) else {
            return;
        };
        if row.how == How::WaitsForItsRedesign {
            row.how = How::HandedTo(first);
            if let Some(reopened) = &mut row.reopened {
                reopened.is_to_close = true;
            }
            self.reached
                .insert("a redesign took the work of a row over");
        } else {
            self.reached
                .insert("another option of a redesign took the work over");
        }
    }

    // ---------- the steps ----------

    /// Decision `at` gets an option of its own number: the first one as its default, and a
    /// later one as another default or by an answer.
    fn rule(&mut self, at: usize) {
        if self.decisions[at].is_closed {
            return;
        }
        let about = self.decisions[at].about;
        let is_first = self.decisions[at].rulings.is_empty();
        let is_for_a_person = self.decisions[at].is_for_a_person;
        // What becomes of the question about any other row that is old or ended is not built.
        if about.is_some_and(|n| {
            let how = self.rows[&n].how;
            if how == How::Replaced {
                return !is_first || !is_for_a_person;
            }
            self.is_old(n) || is_first && how != How::WaitsForItsRedesign
        }) {
            return;
        }
        if about.is_some_and(|n| self.rows[&n].how == How::Replaced) {
            self.reached
                .insert("a person answered about a row that ended with its option");
        }
        let id = self.decisions[at].id.clone();
        let id = id.as_str();
        let draft_no = self.decisions[at].current() + 1;
        let entries = |named: &[Option<u64>]| -> Vec<Value> {
            let entry = |(n, goal): (usize, &Option<u64>)| {
                let mut row = entry_row(&format!("r{n}"), if n == 1 { &["r0"] } else { &[] });
                // No two rows change the same file.
                row["footprint"] = json!({"files": [], "area": ""});
                if let Some(goal) = goal {
                    row["goal"] = json!(format!("GL-{goal}"));
                }
                row
            };
            named.iter().enumerate().map(entry).collect()
        };
        // A redesign without rows would leave its row blocked.
        let count = if about.is_some() {
            1 + self.dice.below(2)
        } else {
            self.dice.below(3)
        };
        let named: Vec<Option<u64>> = (0..count)
            .map(|place| self.named_goal(u64::from(draft_no) + place))
            .collect();
        let rows = entries(&named);
        let undo = self.dice.below(3);
        let plan = json!({"files": [], "config": [], "knobs": [], "prs": [],
            "rows": entries(&vec![None; usize::try_from(undo).unwrap()])});
        let name = format!("O{draft_no}");
        let options = [option_with_rows(&name, &rows), option("Z", "easy")];
        let decision = self.sim.state.decisions.get_mut(&id.into()).unwrap();
        // As a steer leaves it, which no command does to a default yet.
        if decision.state == DecisionState::Defaulted {
            decision.state = DecisionState::Open;
            decision.drafts_ordered = draft_no;
        }
        let draft = with_undo_plan(drafted(id, draft_no, &options), &plan);
        self.sim.input(draft);
        if is_for_a_person || draft_no > 1 && self.is_one_in(10) {
            self.sim.input(answered(id, draft_no, &name, Person::User));
            self.decisions[at].is_closed = true;
        } else {
            // The gate has made the first one by itself.
            self.sim.input(defaulted(id, draft_no, &name));
        }
        if draft_no > 1 {
            self.replace(at, &named);
        } else {
            self.carry(at, &named);
        }
        self.decisions[at].plans.push(undo);
        if draft_no == 4 {
            self.reached.insert("three replacements of one decision");
        }
    }

    /// The goal that a drafter names in a row, which can be gone by then. It comes from the
    /// numbers of the board, so that a board without goals goes as it did.
    fn named_goal(&self, number: u64) -> Option<u64> {
        let last = self.goals.iter().max()?;
        let number = number + self.next_row();
        (!number.is_multiple_of(3)).then_some(1 + number % last)
    }

    fn add(&mut self) {
        let n = self.next_row();
        let mut edges = BTreeSet::new();
        for _ in 0..self.dice.below(3) {
            let mut rows: Vec<u64> = self.rows.keys().copied().collect();
            rows.retain(|n| self.rows[n].repairs.is_none());
            edges.extend(self.pick(&rows));
        }
        // A redesign with an option can hold the undo of another decision.
        let mut decisions: Vec<usize> = (0..self.decisions.len()).collect();
        decisions.retain(|at| *at < 3 || self.decisions[*at].current() > 0);
        let mut needs = BTreeSet::new();
        for _ in 0..self.dice.below(3) {
            needs.extend(self.pick(&decisions));
        }
        let redesigned = self.redesigned_undos();
        if let Some(both) = self.pick(&redesigned).filter(|_| self.is_one_in(2)) {
            needs.extend([both.0, both.1]);
        }
        let goals = self.goals.clone();
        let goal = self.pick(&goals).filter(|_| !self.is_one_in(4));
        // Each of the four sets of a1 and a2 comes up.
        let covers = [1, 2].into_iter().filter(|item| n & item != 0);
        let covers: BTreeSet<u64> = covers.filter(|_| goal.is_some()).collect();
        self.sim.input(EventBody::TaskCreated(TaskCreated {
            goal: goal.map(GoalId),
            covers: covers.iter().map(|n| CriterionId(*n).into()).collect(),
            deps: edges.iter().map(|dep| Edge::done(TaskId(*dep))).collect(),
            needs: needs
                .iter()
                .map(|at| self.decisions[*at].id.as_str().into())
                .collect(),
            footprint: Footprint::default(),
            ..without_area(n)
        }));
        let row = Row {
            goal,
            covers,
            ..Row::new(n, Named::new(), needs, edges)
        };
        self.rows.insert(n, row);
    }

    /// The goals of redesigned rows whose first option is still to be undone.
    fn goals_before_an_undo(&self) -> Vec<u64> {
        let goals = self.undos.iter().filter_map(|((at, _), by)| {
            let is_to_come = by.iter().any(|n| self.rows[n].is_unstarted());
            let about = self.decisions[*at].about.filter(|_| is_to_come)?;
            self.goal_after(about)
        });
        goals.collect()
    }

    /// The next step of a row with a goal to a second option of its redesign. Few boards come
    /// to that by chance.
    fn go_on_with_a_goal(&mut self) {
        let of_a_goal = |n: &u64| self.goal_after(*n).is_some();
        let mut redesigned = self.rows_that(|how| matches!(how, How::HandedTo(_)));
        redesigned.extend(self.rows_that(|how| how == How::WaitsForItsRedesign));
        let of_it = redesigned.iter().filter(|n| of_a_goal(n));
        let decisions = of_it.filter_map(|n| self.rows[n].redesign);
        let decisions: Vec<usize> = decisions
            .filter(|at| self.decisions[*at].current() < 2)
            .collect();
        let mut runs = self.rows_that(|how| how == How::Runs);
        runs.retain(|n| of_a_goal(n) && self.rows[n].repairs.is_none());
        runs.retain(|n| !self.rows[n].has_open_pr());
        if let Some(at) = self.pick(&decisions) {
            self.rule(at);
        } else if self.is_one_in(2) {
            self.ask_for_a_redesign();
        } else if let Some(n) = self.pick(&runs) {
            self.push(n);
        } else {
            self.add();
        }
    }

    /// A person withdraws a goal, and makes another one.
    fn withdraw_a_goal(&mut self) {
        let mut goals = self.goals_before_an_undo();
        if goals.is_empty() {
            goals.clone_from(&self.goals);
        } else {
            self.reached
                .insert("a goal was withdrawn before the undo of its work");
        }
        let gone = self.pick(&goals).unwrap();
        let new = self.goals.iter().max().unwrap() + 1;
        self.sim.input(goal_withdrawn(gone));
        self.sim
            .input(EventBody::GoalCreated(goal(new, 1, &["it works", "fast"])));
        self.withdrawn.insert(gone);
        self.goals.retain(|goal| *goal != gone);
        self.goals.push(new);
    }

    /// For each undo that a redesign has an option for: the decision whose option it undoes,
    /// and that of the redesign.
    fn redesigned_undos(&self) -> Vec<(usize, usize)> {
        let undos = self.rows.iter();
        let undos = undos.filter_map(|(n, row)| Some((self.undoes(*n)?.0, row.redesign?)));
        undos
            .filter(|(_, at)| self.decisions[*at].current() > 0)
            .collect()
    }

    /// The next step of an undo to a second option of its redesign, while another row runs
    /// with both decisions. Few boards come to that by chance.
    fn go_on_with_a_redesigned_undo(&mut self) -> bool {
        let undos: Vec<u64> = self.undos.values().flatten().copied().collect();
        let Some(n) = self.pick(&undos) else {
            return false;
        };
        let row = &self.rows[&n];
        let both = self
            .undoes(n)
            .map(|it| it.0)
            .into_iter()
            .chain(row.redesign);
        let both: BTreeSet<usize> = both.collect();
        match (row.how, row.redesign) {
            (How::Runs, _) if row.pr.is_none() && row.reopened.is_none() => self.push(n),
            (How::IsStuck, _) => self.ask_for_a_redesign(),
            (How::WaitsForItsRedesign, Some(at)) => self.rule(at),
            (How::HandedTo(_), Some(at)) => {
                let mut rows = self.rows.values().filter(|row| row.how == How::Runs);
                if rows.any(|row| row.needs.is_superset(&both)) {
                    self.reached
                        .insert("a redesigned undo got another option while a row ran with both");
                    self.rule(at);
                } else {
                    self.add();
                }
            }
            _ => return false,
        }
        true
    }

    /// The row that came out of `parent` goes on with its options and its needs, and with the
    /// undo that it had: what the run of an undo leaves to a new row is not taken back yet. It
    /// also waits for the answer when the run asked something.
    fn split_off(&mut self, of: u64, asks: Option<Asks>, is_follow_up: bool) -> u64 {
        let n = self.next_row();
        let parent = self.rows[&of].clone();
        let mut needs = parent.needs;
        if let Some(Asks::Known(at)) = asks {
            needs.insert(at);
        }
        let made_for = parent.made_for.union(&parent.ran_with).copied().collect();
        let piece = if is_follow_up { n } else { parent.piece };
        let row = Row {
            waits_for_ever: parent.waits_for_ever || asks == Some(Asks::New),
            is_follow_up,
            split_from: Some(of),
            goal: self.goal_after(of),
            ..Row::new(piece, made_for, needs, BTreeSet::new())
        };
        self.rows.insert(n, row);
        self.hand_the_undo_on(of, n);
        if is_follow_up && asks.is_some() && self.is_an_undo(n) {
            self.reached
                .insert("a part of an undo waited for a decision");
        }
        n
    }

    /// The run of `n` ends with this result, and the core takes it.
    fn report(&mut self, n: u64, mut payload: Value) {
        let run = self.sim.current(n);
        let open = self.rows[&n].pr;
        // A run on an open pull request leaves its head as it was.
        let head = open.map_or_else(|| HEAD.into(), |number| self.head_of(number));
        let attested = open.map(|_| {
            let branch = format!("task/T-{n}");
            payload["branch"] = json!({"name": branch, "head_sha": head});
            attestation(&branch, &head)
        });
        let ended = result(run, worker_payload(&payload), attested);
        let mut decisions = self.sim.input(ended);
        if names(&decisions).contains(&"branch.read_ordered") {
            // What an earlier run left there is on the integration branch by now.
            let mut read = branch_read(run, Some((HEAD, false)));
            if let EventBody::BranchRead(read) = &mut read {
                read.branch = format!("task/T-{n}");
            }
            decisions = self.sim.input(read);
        }
        assert!(
            names(&decisions).contains(&"result.applied"),
            "{decisions:?}"
        );
        if let Some(number) = open
            && names(&decisions).contains(&"pr.open_requested")
        {
            self.sim.input(EventBody::PrOpened(PrReadBack {
                task_id: TaskId(n),
                repo: REPO.into(),
                number,
                head_sha: head,
            }));
        }
    }

    /// The run of `n` did its work. A row with an open pull request waits for that then.
    fn finish_with(&mut self, n: u64, payload: Value) {
        self.report(n, payload);
        let row = self.rows.get_mut(&n).unwrap();
        if row.pr.is_some() {
            row.how = How::IsStuck;
        } else {
            row.how = How::Done;
            self.land(n, None);
        }
    }

    /// The run of `n` leaves the rest to a row that waits for the answer.
    fn ask(&mut self, n: u64, asks: Asks) {
        let name = match asks {
            Asks::New => "q1",
            Asks::Known(at) => &self.decisions[at].id,
        };
        let payload = json!({"outcome": "finish-needs-decision", "needs_decision": name});
        self.report(n, payload);
        let to = self.split_off(n, Some(asks), false);
        let is_unwanted = self.never_starts(n);
        let row = self.rows.get_mut(&n).unwrap();
        row.how = How::HandedTo(to);
        // Nobody wants what somebody opened again.
        if let Some(reopened) = &mut row.reopened {
            reopened.is_to_close = is_unwanted;
        }
    }

    /// The decisions with an option that a run can come to need. The core refuses a question
    /// that the run was told the answer of.
    fn known_decisions(&self, n: u64) -> Vec<usize> {
        let mine = self.undoes(n).map(|(at, _)| at);
        let told: BTreeSet<usize> = self.rows[&n].ran_with.iter().map(|(at, _)| *at).collect();
        let mut known: Vec<usize> = (0..self.decisions.len()).collect();
        known.retain(|at| self.decisions[*at].current() > 0 && !told.contains(at));
        known.retain(|at| Some(*at) != mine);
        known
    }

    /// The run of an undo needs another decision that has an option, so the undos of the two
    /// can come to wait for each other.
    fn ask_for_another_decision(&mut self) {
        let mut runs = self.rows_that(|how| how == How::Runs);
        runs.retain(|n| self.undoes(*n).is_some() && self.rows[n].pr.is_none());
        let Some(n) = self.pick(&runs) else {
            return self.rule_on_one();
        };
        let mut others = self.known_decisions(n);
        let is_to_come = |n: &u64| !self.rows[n].has_ended();
        let undone = self
            .undos
            .iter()
            .filter(|(_, by)| by.iter().any(is_to_come));
        let undone: Vec<usize> = undone.map(|((at, _), _)| *at).collect();
        if others.iter().any(|at| undone.contains(at)) {
            others.retain(|at| undone.contains(at));
        }
        if let Some(at) = self.pick(&others) {
            self.sim.start(self.sim.current(n));
            self.ask(n, Asks::Known(at));
        }
    }

    fn end_a_run(&mut self) {
        let runs = self.rows_that(|how| how == How::Runs);
        let Some(n) = self.pick(&runs) else {
            return;
        };
        let run = self.sim.current(n);
        self.sim.start(run);
        let starts_again = self.rows[&n].deaths < knobs::RELAUNCH_MAX;
        if self.rows[&n].repairs.is_some() {
            if starts_again && self.is_one_in(4) {
                self.sim.input(death(run, Cause::InvalidResult));
                let row = self.rows.get_mut(&n).unwrap();
                row.how = How::Waits;
                row.deaths += 1;
                self.reached.insert("a repair started again");
            } else {
                self.end_a_repair(n);
            }
            return;
        }
        match self.dice.below(6) {
            0 => self.ask(n, Asks::New),
            1 => {
                let asks = match self.dice.below(3) {
                    0 => Some(Asks::New),
                    1 => self.pick(&self.known_decisions(n)).map(Asks::Known),
                    _ => None,
                };
                let needs: Vec<&str> = match asks {
                    Some(Asks::New) => vec!["q1"],
                    Some(Asks::Known(at)) => vec![&self.decisions[at].id],
                    None => vec![],
                };
                let entry = json!({"name": "x", "text": "", "required_tags": [],
                    "footprint": {"files": [], "area": ""}, "needs": needs});
                self.finish_with(n, json!({"outcome": "finish", "follow_ups": [entry]}));
                self.split_off(n, asks, true);
            }
            2 => self.end_as_a_duplicate(n, starts_again),
            3 if starts_again => {
                self.sim.input(death(run, Cause::InvalidResult));
                let row = self.rows.get_mut(&n).unwrap();
                row.how = How::Waits;
                row.deaths += 1;
                if self.is_old(n) {
                    self.reached
                        .insert("a run of an old option had to start again");
                } else if self.never_starts(n) {
                    self.reached
                        .insert("a run of a withdrawn goal had to start again");
                }
            }
            _ => self.finish_with(n, json!({"outcome": "finish"})),
        }
    }

    fn end_as_a_duplicate(&mut self, n: u64, starts_again: bool) {
        let mut others = self.rows_that(|how| {
            matches!(
                how,
                How::Runs | How::IsStuck | How::Done | How::DuplicateOf(_)
            )
        });
        others.retain(|of| *of != n && self.rows[of].repairs.is_none());
        let is_of_an_option = |of: &u64| !self.rows[of].made_for.is_empty() && !self.is_old(*of);
        let of_options: Vec<u64> = others.iter().copied().filter(is_of_an_option).collect();
        if !of_options.is_empty() && self.is_one_in(2) {
            others = of_options;
        }
        // The run does not know that a person dropped that one.
        let dropped: Vec<u64> = self.rows_that(|how| how == How::DroppedByAPerson);
        if !dropped.is_empty() && self.is_one_in(6) {
            others = dropped;
        }
        // An undo is refused whatever it names.
        if self.is_an_undo(n) && self.is_one_in(2) {
            others = self.rows.keys().copied().filter(|of| *of != n).collect();
        }
        let Some(of) = self.pick(&others) else {
            return;
        };
        let followed_by = self.followed_by(of);
        let is_of_an_old_one = followed_by.iter().any(|of| self.is_old(*of));
        // The work of the other one can be undone itself.
        let is_an_undo = self.is_an_undo(n);
        let is_refused = is_of_an_old_one || is_an_undo || followed_by.contains(&n);
        if is_refused && !starts_again {
            return;
        }
        let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
        let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
        self.sim.input(result(self.sim.current(n), payload, None));
        let is_old = self.is_old(n);
        let is_withdrawn = self.is_of_a_withdrawn_goal(n);
        let given_up = self.given_up();
        let row = self.rows.get_mut(&n).unwrap();
        // The new option has the work of an old row, and not the one that it names.
        row.how = if is_old || is_refused {
            How::Waits
        } else {
            if let Some(reopened) = row.reopened.as_mut().filter(|_| is_withdrawn) {
                reopened.is_to_close = true;
            }
            How::DuplicateOf(of)
        };
        if is_refused && !is_old {
            row.deaths += 1;
        }
        self.note_the_lost_duplicates(n, &given_up);
        if is_old {
            return;
        }
        if is_an_undo {
            self.reached
                .insert("an undo was no duplicate of another task");
        } else if is_of_an_old_one {
            self.reached
                .insert("a task was no duplicate of work for an old option");
        }
    }

    fn head_of(&self, number: u64) -> String {
        let pushed = self.pushed.get(&number);
        pushed.cloned().unwrap_or_else(|| HEAD.into())
    }

    /// What GitHub shows of a pull request with a check that somebody stopped.
    fn shown(&self, number: u64, state: PrState) -> PrObserved {
        let mergeable = if self.conflicts.contains(&number) {
            Mergeable::Conflicting
        } else {
            Mergeable::Mergeable
        };
        PrObserved {
            pr: number,
            state,
            mergeable,
            merge_commit_sha: (state == PrState::Merged).then(|| "c".repeat(40)),
            observed_at: self.sim.clock,
            ..observation(&self.head_of(number), STOPPED)
        }
    }

    fn show(&mut self, number: u64, state: PrState) {
        self.sim.input(observed(self.shown(number, state)));
    }

    /// The close that the core asked for, or that of a person.
    fn show_the_close_of(&mut self, number: u64) {
        let record = self.sim.state.landing(&pr(number)).unwrap();
        if let Some(asked) = record.close_requested() {
            let close = asked.clone();
            self.sim.input(EventBody::PrClosed(PrClosed {
                close,
                merge_commit_sha: None,
            }));
        } else {
            self.show(number, PrState::Closed);
        }
    }

    /// Whether a repair was for the head of the pull request. It ended with a close, and
    /// somebody opened the pull request again. The core adds no second one for that head.
    fn was_repaired(&self, number: u64) -> bool {
        self.repaired.contains(&(number, self.head_of(number)))
    }

    /// GitHub shows a conflict on a pull request, and the core adds the repair. A third one
    /// would come near the investigator of the pull request. The one before it has nothing to do any more.
    fn show_a_conflict(&mut self) {
        let mut open = self.rows_that(|how| how == How::IsStuck);
        open.retain(|n| {
            let row = &self.rows[n];
            let is_new = row.pr.is_some_and(|number| !self.was_repaired(number));
            is_new
                && !self.is_out_of_sight(row)
                && !row.is_unstuck
                && !self.is_under_repair(*n)
                && !self.waits_for_a_repair(*n)
                && self.repairs_of(*n).len() < 2
        });
        let old = open.iter().copied().filter(|n| self.never_starts(*n));
        let old: Vec<u64> = old.collect();
        if !old.is_empty() && self.is_one_in(2) {
            open = old;
        }
        let Some(n) = self.pick(&open).filter(|_| !self.is_stopped) else {
            return;
        };
        let number = self.rows[&n].pr.unwrap();
        self.conflicts.insert(number);
        self.repaired.insert((number, self.head_of(number)));
        self.show(number, PrState::Open);
        let repair = self.next_row();
        let goal = self.goal_after(n);
        if self.repairs_of(n).contains(&How::Rests) {
            self.reached.insert("a repair came after another one");
        }
        self.end_the_repairs_of(n, How::HandedTo(repair), How::HandedTo(repair));
        let row = Row {
            repairs: Some(n),
            goal,
            ..Row::new(
                repair,
                Named::new(),
                self.rows[&n].needs.clone(),
                BTreeSet::new(),
            )
        };
        self.rows.insert(repair, row);
    }

    /// The repair pushes a head without the conflict. The run of one that nobody can read
    /// goes on.
    fn end_a_repair(&mut self, n: u64) {
        let of = self.rows[&n].repairs.unwrap();
        if self.is_out_of_sight(&self.rows[&of]) {
            return;
        }
        let number = self.rows[&of].pr.unwrap();
        let run = self.sim.current(n);
        self.sim.input(turn(run, 1));
        self.sim.advance(Span::secs(1));
        let head = format!("{n:040x}");
        let pushed = fixer_pushed(run, &format!("task/T-{of}"), &head);
        self.sim.input(pushed);
        self.pushed.insert(number, head);
        self.conflicts.remove(&number);
        self.show(number, PrState::Open);
        self.rows.get_mut(&n).unwrap().how = How::Rests;
        self.reached.insert("a repair pushed");
    }

    /// A run ends with commits that no pull request has yet.
    fn ask_for_a_pull_request(&mut self) {
        let mut runs = self.rows_that(|how| how == How::Runs);
        runs.retain(|n| self.rows[n].pr.is_none() && self.rows[n].repairs.is_none());
        let found = runs
            .iter()
            .copied()
            .filter(|n| self.rows[n].reopened.is_some());
        let found: Vec<u64> = found.collect();
        if !found.is_empty() {
            runs = found;
        }
        if let Some(n) = self.pick(&runs) {
            self.push(n);
        }
    }

    /// The run of `n` ends, and asks for a pull request.
    fn push(&mut self, n: u64) {
        let run = self.sim.current(n);
        self.sim.start(run);
        let branch = format!("task/T-{n}");
        let payload = json!({"outcome": "finish", "branch": {"name": branch, "head_sha": HEAD},
            "pr": {"title": "do the thing", "body_md": "done"}});
        let attested = attestation(&branch, HEAD);
        self.sim
            .input(result(run, worker_payload(&payload), Some(attested)));
        let row = self.rows.get_mut(&n).unwrap();
        row.how = How::IsStuck;
        row.without = Without::Opening;
        if !self.is_one_in(3) {
            self.open_the_pull_request_of(n);
        }
    }

    /// It waits for a person.
    fn open_the_pull_request_of(&mut self, n: u64) {
        let reopened = self.rows[&n].reopened.map(|it| it.number);
        let found = reopened.filter(|number| !self.unread.contains(number));
        if let Some(number) = found.filter(|_| self.is_one_in(2)) {
            self.link_again(n, number);
            return;
        }
        self.prs += 1;
        let number = self.prs;
        self.sim.input(EventBody::PrOpened(PrReadBack {
            task_id: TaskId(n),
            repo: REPO.into(),
            number,
            head_sha: HEAD.into(),
        }));
        self.show(number, PrState::Open);
        let row = self.rows.get_mut(&n).unwrap();
        row.without = Without::Nothing;
        row.pr = Some(number);
    }

    /// The branch has an open pull request already, because somebody opened it again.
    fn link_again(&mut self, n: u64, number: u64) {
        self.sim.input(EventBody::PrUpdated(PrReadBack {
            task_id: TaskId(n),
            repo: REPO.into(),
            number,
            head_sha: HEAD.into(),
        }));
        self.pushed.remove(&number);
        self.conflicts.remove(&number);
        self.show(number, PrState::Open);
        let row = self.rows.get_mut(&n).unwrap();
        row.without = Without::Nothing;
        row.pr = Some(number);
        row.reopened = None;
        self.reached
            .insert("the core found a pull request that somebody had opened again");
    }

    /// Somebody opens a closed pull request again. The row does not link it any more, or it
    /// has ended.
    fn open_a_pull_request_again(&mut self) {
        let mut closed: Vec<u64> = self.rows.keys().copied().collect();
        closed.retain(|n| self.rows[n].closed.is_some() && self.rows[n].reopened.is_none());
        // The run of one that has not ended can find it.
        let live = closed.iter().copied().filter(|n| !self.rows[n].has_ended());
        let live: Vec<u64> = live.collect();
        if !live.is_empty() && self.is_one_in(2) {
            closed = live;
        }
        let Some(n) = self.pick(&closed) else {
            return;
        };
        self.open_again(n);
    }

    fn open_again(&mut self, n: u64) {
        let row = self.rows.get_mut(&n).unwrap();
        let number = row.closed.take().unwrap();
        row.reopened = Some(Reopened {
            number,
            is_to_close: false,
        });
        self.show(number, PrState::Open);
    }

    fn end_a_reopened_pull_request(&mut self) {
        let mut open: Vec<u64> = self.rows.keys().copied().collect();
        open.retain(|n| {
            let reopened = self.rows[n].reopened;
            reopened.is_some_and(|it| !self.deleted.contains(&it.number))
        });
        if let Some(n) = self.pick(&open) {
            self.end_the_reopened_one_of(n);
        }
    }

    fn end_the_reopened_one_of(&mut self, n: u64) {
        // The merge of its last pull request would end a row that waits for a redesign.
        let is_merged = self.rows[&n].how != How::WaitsForItsRedesign && self.is_one_in(3);
        self.end_the_reopened(n, is_merged);
    }

    fn end_the_reopened(&mut self, n: u64, is_merged: bool) {
        let number = self.rows[&n].reopened.unwrap().number;
        if is_merged {
            self.show(number, PrState::Merged);
        } else {
            self.show_the_close_of(number);
        }
        self.unread.remove(&number);
        let row = self.rows.get_mut(&n).unwrap();
        row.reopened = None;
        row.closed = (!is_merged).then_some(number);
        if is_merged {
            self.land(n, Some(number));
        }
    }

    /// An investigator said that no repair of the work helps.
    fn ask_for_a_redesign(&mut self) {
        let mut stuck = self.rows_that(|how| how == How::IsStuck);
        stuck.retain(|n| {
            let row = &self.rows[n];
            let mut repairs = self.repairs_of(*n).into_iter();
            !self.never_starts(*n)
                && !row.is_unstuck
                && row.without != Without::Opening
                && !repairs.any(|how| matches!(how, How::Waits | How::Runs | How::Rests))
        });
        let undo = stuck.iter().copied().filter(|n| self.is_an_undo(*n));
        let undo: Vec<u64> = undo.collect();
        let with_goal = stuck.iter().copied();
        let with_goal = with_goal.filter(|n| self.goal_after(*n).is_some());
        let with_goal: Vec<u64> = with_goal.collect();
        if !with_goal.is_empty() && self.is_one_in(2) {
            stuck = with_goal;
        } else if !undo.is_empty() && self.is_one_in(2) {
            stuck = undo;
        }
        // Each one has as many options as the first three decisions.
        let is_enough = self.decisions.len() == 6;
        let Some(n) = self.pick(&stuck).filter(|_| !is_enough) else {
            return;
        };
        let id = format!("D-{}", self.sim.state.decisions.len() + 1);
        self.sim.input(EventBody::DecisionRaised(DecisionRaised {
            source: DecisionSource::Redesign,
            subject: Some(DecisionSubject::Task { task_id: TaskId(n) }),
            raised_by: None,
            ..question(&id)
        }));
        let blocked = TaskState::Blocked {
            reason: BlockedReason::Redesign,
        };
        let from = TaskState::Running;
        self.sim
            .input(changed(n, from, blocked, TransitionCause::Redesign));
        if self.is_an_undo(n) {
            self.reached.insert("an undo was redesigned");
        }
        let row = self.rows.get_mut(&n).unwrap();
        row.how = How::WaitsForItsRedesign;
        row.redesign = Some(self.decisions.len());
        let is_for_a_person = self.is_one_in(3);
        if is_for_a_person {
            let mark = marked(&id, "a person has to look", Person::User);
            self.sim.input(EventBody::DecisionMarkedFundamental(mark));
        }
        self.decisions.push(Known {
            id,
            about: Some(n),
            is_for_a_person,
            ..Known::default()
        });
    }

    fn end_an_opening(&mut self) {
        let mut asked = self.rows_that(|how| how == How::IsStuck);
        asked.retain(|n| self.rows[n].without == Without::Opening);
        let Some(n) = self.pick(&asked) else {
            return;
        };
        if self.is_one_in(3) {
            self.open_the_pull_request_of(n);
            return;
        }
        let failed = EventBody::EffectFailed(EffectFailed {
            effect: Effect::OpenPr {
                task_id: TaskId(n),
                at: self.sim.current(n),
            },
            refusals: 10,
            failing_s: 900,
            reason: "GitHub answered 422: Validation Failed".into(),
        });
        self.sim.input(failed);
        self.rows.get_mut(&n).unwrap().without = Without::GivenUp;
    }

    fn unstick(&mut self) {
        let stuck = self.rows_that(|how| how == How::IsStuck);
        let Some(n) = self.pick(&stuck) else {
            return;
        };
        let command = unstick(n, "again");
        let is_old = self.never_starts(n);
        let row = &self.rows[&n];
        // A run of the row would leave the conflict, and the next repair would come at once.
        if !is_old && self.waits_for_a_repair(n) {
            return;
        }
        let is_taken = !is_old
            && !row.is_unstuck
            && row.without != Without::Opening
            && !self.is_under_repair(n);
        let answer = admitted(&self.sim.state, &command);
        assert_eq!(answer.is_ok(), is_taken, "T-{n}: {answer:?}");
        // One that is recorded all the same changes nothing.
        self.sim.input(command);
        self.rows.get_mut(&n).unwrap().is_unstuck |= is_taken;
        if is_taken {
            self.end_the_repairs_of(n, How::HandedTo(n), How::HandedTo(n));
        }
        if is_old {
            self.reached.insert("an unstick of an old row was refused");
        }
    }

    fn is_out_of_sight(&self, row: &Row) -> bool {
        row.pr.is_some_and(|number| self.unread.contains(&number))
    }

    /// A poll no longer reads an open pull request, or reads it again. One that was deleted
    /// never comes back. A row that is not old, undoes nothing and has not ended would wait
    /// for ever then, so this happens only to the others.
    fn lose_sight_of_a_pull_request(&mut self) {
        let mut open: Vec<u64> = self.rows.keys().copied().collect();
        open.retain(|n| self.rows[n].has_open_pr());
        let undo: Vec<u64> = open
            .iter()
            .copied()
            .filter(|n| self.is_an_undo(*n))
            .collect();
        if !undo.is_empty() && self.is_one_in(2) {
            open = undo;
        }
        let Some(n) = self.pick(&open) else {
            return;
        };
        let numbers: Vec<u64> = self.rows[&n].open_prs().collect();
        let number = self.pick(&numbers).unwrap();
        let mut repairs = self.repairs_of(n).into_iter();
        let is_in_repair = repairs.any(|how| matches!(how, How::Waits | How::Runs));
        let can_go = self.never_starts(n) || self.is_an_undo(n) || self.rows[&n].has_ended();
        if can_go && !is_in_repair && self.is_one_in(2) {
            self.deleted.insert(number);
        }
        if self.deleted.contains(&number) && self.unread.contains(&number) {
            return;
        }
        if self.unread.insert(number) {
            self.sim.input(EventBody::GhPrUnreadable(PrUnreadable {
                repo: REPO.into(),
                pr: number,
                reason: GONE.into(),
            }));
        } else {
            self.unread.remove(&number);
            self.show(number, PrState::Open);
        }
    }

    /// A person merges or closes one that waits, or GitHub shows a close that the core
    /// asked for.
    fn end_a_pull_request(&mut self) {
        let mut open = self.rows_that(|how| !matches!(how, How::Waits | How::Runs));
        open.retain(|n| {
            let is_there = |number| !self.deleted.contains(&number);
            self.rows[n].pr.is_some_and(is_there) && !self.is_under_repair(*n)
        });
        let Some(n) = self.pick(&open) else {
            return;
        };
        let end = match self.dice.below(8) {
            0 if self.rows[&n].how == How::WaitsForItsRedesign => End::Merged,
            _ if self.rows[&n].how != How::IsStuck => End::Closed,
            0..=1 => End::Merged,
            2..=3 => End::MergedElsewhere,
            _ => End::Closed,
        };
        self.end_the_pull_request_of(n, end);
    }

    fn end_the_pull_request_of(&mut self, n: u64, end: End) {
        let number = self.rows[&n].pr.unwrap();
        match end {
            End::Merged => self.show(number, PrState::Merged),
            End::MergedElsewhere => {
                self.sim.input(observed(PrObserved {
                    base: "release".into(),
                    ..self.shown(number, PrState::Merged)
                }));
            }
            End::Closed => self.show_the_close_of(number),
        }
        match end {
            // The one that pushed waits for a run on the integration branch.
            End::Merged => {
                self.end_the_repairs_of(n, How::Done, How::Rests);
                self.land(n, Some(number));
            }
            End::MergedElsewhere | End::Closed => {
                self.end_the_repairs_of(n, How::LostItsPullRequest, How::LostItsPullRequest);
            }
        }
        self.unread.remove(&number);
        let is_old = self.is_old(n);
        let row = self.rows.get_mut(&n).unwrap();
        row.pr = None;
        if let End::Closed = end {
            row.closed = Some(number);
        }
        if row.how == How::WaitsForItsRedesign && matches!(end, End::Merged) {
            row.how = How::Done;
        }
        if row.how != How::IsStuck {
            return;
        }
        match end {
            End::Merged => row.how = How::Done,
            End::MergedElsewhere => row.without = Without::MergedElsewhere,
            End::Closed => {
                row.how = How::Waits;
                if is_old {
                    self.reached.insert("a close ended an old row");
                }
            }
        }
        // An `unstick` that waits for the end of a STOP does that for the new state too.
        if row.how != How::IsStuck {
            row.is_unstuck = false;
            row.deaths = 0;
        }
    }

    fn change_the_stop(&mut self) {
        let scope = StopScope::Hard;
        self.sim.input(if self.is_stopped {
            EventBody::StopCleared(StopCleared { scope })
        } else {
            EventBody::StopSet(StopSet {
                scope,
                until: T0 + Span::hours(9),
                reason: "maintenance".into(),
            })
        });
        self.is_stopped = !self.is_stopped;
    }

    /// An unstick that still waits ends with the row.
    fn drop_by_a_person(&mut self, n: u64) {
        let given_up = self.given_up();
        self.sim.input(drop_task(n));
        self.end_the_repairs_of(n, How::LostItsPullRequest, How::LostItsPullRequest);
        if let Some(ruling) = self.undoes(n) {
            if self.is_out_of_sight(&self.rows[&n]) {
                self.reached
                    .insert("a person dropped an undo with a pull request out of sight");
            }
            self.note_what_is_not_undone(n, ruling);
        }
        let is_unwanted = self.never_starts(n);
        let row = self.rows.get_mut(&n).unwrap();
        row.how = How::DroppedByAPerson;
        row.is_unstuck = false;
        if let Some(reopened) = &mut row.reopened {
            reopened.is_to_close = is_unwanted;
        }
        self.note_the_lost_duplicates(n, &given_up);
    }

    /// Whoever drops a row with an undo learns that, unless the work is elsewhere. Work of the
    /// row can have merged, and something of the option can still be left.
    fn note_what_is_not_undone(&mut self, n: u64, ruling: Ruled) {
        if self.has_left_its_undo(n) {
            return;
        }
        let mut rest = self.has_the_undo(ruling);
        rest.retain(|it| *it != n && self.rows[it].how != How::DroppedByAPerson);
        if !rest.is_empty() {
            self.reached.insert("a person dropped a part of an undo");
        }
        self.not_undone.insert(n, rest);
        if self.undos[&ruling][0] != n {
            self.reached
                .insert("a person dropped a task that had the undo of another one");
        }
    }

    /// Whether `core task drop` takes the row.
    fn can_drop(&self, n: u64) -> bool {
        let row = &self.rows[&n];
        // The core closes such a one only for an old row.
        let reopened = row.reopened.map(|it| it.number);
        let is_in_the_way = reopened.is_some_and(|it| !self.unread.contains(&it));
        match row.how {
            _ if self.is_under_repair(n) => false,
            How::WaitsForItsRedesign if self.is_out_of_sight(row) && self.is_an_undo(n) => {
                !is_in_the_way
            }
            How::Waits | How::WaitsForItsRedesign => {
                reopened.is_none() && row.without != Without::GivenUp
            }
            How::IsStuck => match row.without {
                Without::MergedElsewhere => true,
                Without::GivenUp => self.never_starts(n),
                Without::Opening => false,
                Without::Nothing => {
                    let can_end = self.is_an_undo(n) && !is_in_the_way;
                    self.is_out_of_sight(row) && (self.never_starts(n) || can_end)
                }
            },
            How::Runs
            | How::Done
            | How::HandedTo(_)
            | How::DuplicateOf(_)
            | How::DroppedByAPerson
            | How::Replaced
            | How::Withdrawn
            | How::Rests
            | How::LostItsPullRequest => false,
        }
    }

    fn drop_a_row(&mut self) {
        let mut ends = self.rows_that(|how| how == How::IsStuck);
        if ends.iter().all(|n| !self.can_drop(*n)) || self.is_one_in(2) {
            ends = self.rows_that(|how| matches!(how, How::Waits | How::WaitsForItsRedesign));
            ends.retain(|n| self.rows[n].repairs.is_none());
        }
        ends.retain(|n| self.can_drop(*n));
        if let Some(n) = self.pick(&ends) {
            self.drop_by_a_person(n);
        }
    }

    /// The next step to a row that a person drops when work of it or of a row before it has
    /// merged. Few boards come to that by chance.
    fn go_on_to_a_drop_after_a_merge(&mut self) {
        if self.is_stopped && self.is_one_in(6) {
            return self.change_the_stop();
        }
        let merged = self.branch.keys().filter(|n| self.stays(**n));
        let had_it = merged.flat_map(|n| reach(*n, |n| self.went_on_in(*n)));
        let mut had_it: Vec<u64> = had_it.collect();
        had_it.retain(|n| self.rows[n].is_unstarted() && self.can_drop(*n));
        let mut live: Vec<u64> = self.rows.keys().copied().collect();
        live.retain(|n| !self.rows[n].has_ended() && !self.never_starts(*n));
        let mut reopened = live.clone();
        reopened.retain(|n| {
            let row = &self.rows[n];
            let is_there = row
                .reopened
                .is_some_and(|it| !self.deleted.contains(&it.number));
            is_there && row.how != How::WaitsForItsRedesign
        });
        let mut closed = live.clone();
        closed.retain(|n| self.rows[n].closed.is_some() && self.rows[n].reopened.is_none());
        let mut open = live;
        open.retain(|n| {
            let row = &self.rows[n];
            let is_there = |number| !self.deleted.contains(&number);
            row.how == How::IsStuck
                && row.pr.is_some_and(is_there)
                && !row.is_unstuck
                && !self.is_under_repair(*n)
        });
        if let Some(n) = self.pick(&had_it) {
            self.drop_by_a_person(n);
        } else if let Some(n) = self.pick(&reopened) {
            self.end_the_reopened(n, true);
        } else if let Some(n) = self.pick(&closed) {
            self.open_again(n);
        } else if let Some(n) = self.pick(&open) {
            if !self.is_stopped && self.is_one_in(2) {
                self.change_the_stop();
                self.settle();
            }
            self.end_the_pull_request_of(n, End::Closed);
        } else if self.is_stopped {
            self.change_the_stop();
        } else {
            self.ask_for_a_pull_request();
        }
    }

    fn rule_on_one(&mut self) {
        // An option whose row has the undo of another decision, and work that needs both.
        let with = self.undos.values().flatten().filter(|n| !self.is_old(**n));
        let behind: BTreeSet<usize> = with
            .flat_map(|n| self.rows[n].made_for.iter().map(|(at, _)| *at))
            .collect();
        let behind: Vec<usize> = behind.into_iter().collect();
        let behind = self.pick(&behind).filter(|_| self.is_one_in(2));
        let any = usize::try_from(self.dice.below(3)).unwrap();
        self.rule(behind.unwrap_or(any));
    }

    fn rule_on_a_redesign(&mut self) {
        let mut redesigns: Vec<usize> = (3..self.decisions.len()).collect();
        let is_left = |at: &usize| {
            let known = &self.decisions[*at];
            let has_ended = |n| self.rows[&n].how == How::Replaced;
            known.is_for_a_person && !known.is_closed && known.about.is_some_and(has_ended)
        };
        let left: Vec<usize> = redesigns.iter().copied().filter(is_left).collect();
        if !left.is_empty() {
            redesigns = left;
        }
        if let Some(at) = self.pick(&redesigns) {
            self.rule(at);
        }
    }

    fn step(&mut self) {
        if self.is_for_drops && self.is_one_in(3) {
            self.go_on_to_a_drop_after_a_merge();
            self.settle();
            return;
        }
        let is_soon = !self.goals_before_an_undo().is_empty();
        if !self.goals.is_empty() && self.is_one_in(if is_soon { 2 } else { 20 }) {
            self.withdraw_a_goal();
            self.settle();
            return;
        }
        if !self.goals.is_empty() && self.is_one_in(4) {
            self.go_on_with_a_goal();
            self.settle();
            return;
        }
        if self.is_for_rings && self.is_one_in(3) {
            self.ask_for_another_decision();
            self.settle();
            return;
        }
        if self.is_one_in(5) && self.go_on_with_a_redesigned_undo() {
            self.settle();
            return;
        }
        match self.dice.below(32) {
            0..=2 => self.rule_on_one(),
            3..=5 => self.add(),
            6 => self.drop_a_row(),
            7..=8 => self.ask_for_a_pull_request(),
            9..=10 => self.unstick(),
            11 => self.end_a_pull_request(),
            12 => self.change_the_stop(),
            13..=14 => self.end_an_opening(),
            15 | 29 => self.lose_sight_of_a_pull_request(),
            22..=23 => self.show_a_conflict(),
            24..=25 => self.ask_for_a_redesign(),
            26 => self.rule_on_a_redesign(),
            27 => self.open_a_pull_request_again(),
            28 => self.end_a_reopened_pull_request(),
            30..=31 => self.ask_for_another_decision(),
            // No run starts under a STOP, so little ends.
            16..=17 if self.is_stopped => self.unstick(),
            18 if self.is_stopped => self.rule_on_one(),
            // These come up only while the task runs again.
            19..=20 if self.runs_with(|row| row.closed) => self.open_a_pull_request_again(),
            19..=21 if self.runs_with(|row| row.reopened.map(|it| it.number)) => {
                self.ask_for_a_pull_request();
            }
            _ => self.end_a_run(),
        }
        self.settle();
    }

    fn runs_with(&self, number: impl Fn(&Row) -> Option<u64>) -> bool {
        let mut runs = self.rows.values().filter(|row| row.how == How::Runs);
        runs.any(|row| number(row).is_some())
    }

    /// The next thing that ends: a run, the wait of a row for a person, or a pull request that
    /// nobody deleted. A repair ends before its pull request.
    fn end_one(&mut self) -> bool {
        let is_there = |number: &u64| !self.deleted.contains(number);
        let is_open = |(_, row): &(&u64, &Row)| {
            let is_live = matches!(row.how, How::Runs | How::IsStuck | How::WaitsForItsRedesign);
            let has_one = || row.open_prs().any(|number| is_there(&number));
            is_live || row.how != How::Waits && has_one()
        };
        let mut repairs = self.rows.iter().filter(|(_, row)| row.repairs.is_some());
        let open = repairs.find(is_open);
        let open = open.or_else(|| self.rows.iter().find(is_open));
        let Some((n, row)) = open.map(|(n, row)| (*n, row.clone())) else {
            return false;
        };
        let is_old = self.never_starts(n);
        match (row.how, row.without) {
            (How::Runs, _) if row.repairs.is_some() => {
                let number = self.rows[&row.repairs.unwrap()].pr.unwrap();
                if self.unread.remove(&number) {
                    self.show(number, PrState::Open);
                }
                self.sim.start(self.sim.current(n));
                self.end_a_repair(n);
            }
            (How::Runs, _) => {
                self.sim.start(self.sim.current(n));
                self.finish_with(n, json!({"outcome": "finish"}));
            }
            (How::WaitsForItsRedesign, _) => self.rule(row.redesign.unwrap()),
            (How::IsStuck, Without::Opening) => self.open_the_pull_request_of(n),
            (How::IsStuck, Without::GivenUp | Without::MergedElsewhere) if is_old => {
                self.drop_by_a_person(n);
            }
            (How::IsStuck, Without::GivenUp | Without::MergedElsewhere) => {
                self.sim.input(unstick(n, "again"));
                self.end_the_repairs_of(n, How::HandedTo(n), How::HandedTo(n));
                self.rows.get_mut(&n).unwrap().is_unstuck = true;
            }
            _ if row.pr.as_ref().is_some_and(is_there) => {
                let is_wanted = row.how == How::IsStuck && !is_old;
                let end = if is_wanted { End::Merged } else { End::Closed };
                self.end_the_pull_request_of(n, end);
            }
            // The pull request of the row was deleted, so a drop is the only way out.
            _ if self.can_drop(n) => self.drop_by_a_person(n),
            _ => self.end_the_reopened_one_of(n),
        }
        true
    }

    /// No option comes any more, each run ends and each pull request too.
    fn come_to_an_end(&mut self, place: &str) {
        if self.is_stopped {
            self.change_the_stop();
            self.settle();
        }
        while self.end_one() {
            self.settle();
            self.assert_as_the_model_says(&format!("{place}, at its end"));
        }
        let waits = self.waits();
        for n in &self.rows_that(|how| how == How::Waits) {
            let mut ahead = reach(*n, |n| waits.get(n)).into_iter();
            assert!(
                ahead.any(|n| waits.contains_key(&n) && self.has_a_reason_to_wait(n)),
                "{place}: T-{n} waits for ever: {:?}",
                self.rows[n]
            );
        }
    }

    /// A question that nobody answered, or an alert on a lost edge.
    fn has_a_reason_to_wait(&self, n: u64) -> bool {
        let row = &self.rows[&n];
        let mut needs = row.needs.iter();
        let mut edges = row.edges.iter();
        row.waits_for_ever
            || needs.any(|at| self.decisions[*at].current() == 0)
            || edges.any(|dep| self.is_lost(*dep))
    }

    // ---------- the core ----------

    /// No old row waits for ever: a person does what the refusal of an `unstick` names, and
    /// that ends the row. One that the core still opens a pull request for waits for the core.
    fn assert_a_person_can_end_each_old_row(&mut self, place: &str) {
        for n in self.rows_that(|how| how == How::IsStuck) {
            // The run on its branch ends first.
            if self.is_under_repair(n) {
                continue;
            }
            let row = &self.rows[&n];
            let scene = match row.without {
                Without::Nothing if self.is_out_of_sight(row) => {
                    "a drop would end an old row with a pull request out of sight"
                }
                Without::Nothing => "a close would end an old row",
                Without::GivenUp => "a drop would end an old row without a pull request",
                Without::MergedElsewhere => "a drop would end an old row that was merged elsewhere",
                Without::Opening => continue,
            };
            if self.never_starts(n) {
                self.assert_a_person_can_end(n, place);
                self.reached.insert(scene);
            }
        }
    }

    fn assert_a_person_can_end(&self, n: u64, place: &str) {
        let refused = admitted(&self.sim.state, &unstick(n, "again"))
            .unwrap_err()
            .0;
        let (_, way_out) = refused.split_once("so no new run of it starts. ").unwrap();
        let step = if let Some(close) = way_out.strip_prefix("Close acme/widgets#") {
            let (number, _) = close.split_once(' ').unwrap();
            observed(self.shown(number.parse().unwrap(), PrState::Closed))
        } else {
            let drop = format!("`core task drop T-{n} --reason <text>` ends it");
            assert_eq!(way_out, drop, "{place}");
            drop_task(n)
        };
        assert_eq!(admitted(&self.sim.state, &step), Ok(()), "{place}, T-{n}");
        let mut later = Sim {
            state: self.sim.state.clone(),
            clock: self.sim.clock,
            log: Vec::new(),
            defaults_apply: self.sim.defaults_apply,
        };
        later.input(step);
        let ended = later.task_state(n);
        assert!(
            matches!(ended, TaskState::Dropped { .. }),
            "{place}, T-{n}: {refused}, and it is {ended:?}"
        );
    }

    /// What the core says of the row, in the words of the model.
    fn how_it_stands(&self, task: &state::Task, row: &Row, place: &str) -> How {
        let state = &self.sim.state;
        let n = task.task_id;
        match &task.state {
            TaskState::Queued { .. } => How::Waits,
            TaskState::Running if state.has_live_attempt(task) => How::Runs,
            TaskState::Running if row.repairs.is_some() => How::Rests,
            TaskState::Running => How::IsStuck,
            TaskState::Done { finished_by } => {
                finished_by.map_or(How::Done, |to| How::HandedTo(to.0))
            }
            TaskState::Dropped { reason } => match reason {
                DropReason::User => How::DroppedByAPerson,
                DropReason::DuplicateOf { task_id } => How::DuplicateOf(task_id.0),
                DropReason::RulingReplaced { decision_id } => {
                    let old = self.old_in(row);
                    let is_it = |at: &usize| decision_id.0 == self.decisions[*at].id;
                    assert!(old.iter().any(is_it), "{place}, {n}: {decision_id}");
                    How::Replaced
                }
                DropReason::PrClosed => How::LostItsPullRequest,
                DropReason::GoalWithdrawn { goal_id } => {
                    assert_eq!(Some(goal_id.0), row.goal, "{place}, {n}");
                    How::Withdrawn
                }
                DropReason::Redesign => unreachable!("{place}, {n}"),
            },
            TaskState::Blocked {
                reason: BlockedReason::Redesign,
            } => How::WaitsForItsRedesign,
            TaskState::Paused { .. } | TaskState::Blocked { .. } => {
                unreachable!("{place}, {n}: {:?}", task.state)
            }
        }
    }

    fn assert_as_the_model_says(&mut self, place: &str) {
        self.assert_what_nobody_covers(place);
        let state = &self.sim.state;
        assert_eq!(state.tasks.len(), self.rows.len(), "{place}");
        for (at, decision) in self.decisions.iter().enumerate() {
            let replaced = &state.decisions[&decision.id.as_str().into()].replaced;
            let undone_by = replaced.iter().map(|old| {
                let rows = old.undone_by.iter().map(|row| row.0);
                (old.ruling.ruling_no, rows.collect())
            });
            let undone_by: Vec<(u32, Vec<u64>)> = undone_by.collect();
            let expected = (1..decision.current()).map(|no| {
                let rows = self.undos.get(&(at, no));
                (no, rows.cloned().unwrap_or_default())
            });
            let expected: Vec<_> = expected.collect();
            assert_eq!(undone_by, expected, "{place}, {}", decision.id);
        }
        for piece in self.pieces() {
            assert_ne!(self.fate(piece), Fate::Missing, "{place}, T-{piece}");
        }
        for (n, row) in &self.rows {
            let task = &state.tasks[&TaskId(*n)];
            let how = self.how_it_stands(task, row, place);
            assert_eq!(how, row.how, "{place}, T-{n}: {row:?}");
            assert_eq!(task.goal.map(|goal| goal.0), row.goal, "{place}, T-{n}");
            assert_eq!(task.covers, items(&row.covers), "{place}, T-{n}");
            let repairs = task.fix_of.as_ref().map(|fix| fix.task_id.0);
            assert_eq!(repairs, row.repairs, "{place}, T-{n}");
            let edges: BTreeSet<u64> = task.deps.keys().map(|dep| dep.0).collect();
            assert_eq!(edges, row.edges, "{place}, T-{n}");
            let mut copies = self.rows.iter().filter(|(_, it)| it.copy == Some(*n));
            let copy_of = copies.next().map(|(of, _)| TaskId(*of));
            assert_eq!(task.copy_of, copy_of, "{place}, T-{n}");
            let named = |ruling: &RulingRef| {
                let mut decisions = self.decisions.iter();
                let at = decisions.position(|it| ruling.decision_id.0 == it.id);
                (at.unwrap(), ruling.ruling_no)
            };
            let ran_with: Named = task.ran_with.iter().map(named).collect();
            assert_eq!(ran_with, row.ran_with, "{place}, T-{n}");
            assert_eq!(task.unstick.is_some(), row.is_unstuck, "{place}, T-{n}");
            self.assert_pull_request(*n, row, place);
        }
        for (n, row) in &self.rows {
            self.assert_what_a_person_can_end(*n, row, place);
        }
        let on = |kind| -> BTreeSet<u64> {
            let alerts = state.alerts.iter().filter(|alert| alert.kind == kind);
            let on = alerts.filter_map(|alert| {
                let Subject::Task { task_id } = alert.subject else {
                    return None;
                };
                Some(task_id.0)
            });
            on.collect()
        };
        assert_eq!(on(AlertKind::FollowUpsDropped), self.told, "{place}");
        let not_undone: BTreeSet<u64> = self.not_undone.keys().copied().collect();
        assert_eq!(on(AlertKind::OptionNotUndone), not_undone, "{place}");
        let merged = state.alerts.iter().filter_map(|alert| {
            let (AlertKind::OptionNotUndone, Subject::Pr { pr }) = (alert.kind, &alert.subject)
            else {
                return None;
            };
            let detail = &alert.detail;
            let named = (
                named_after(detail, "have started: "),
                named_after(detail, "its undo: "),
            );
            Some((pr.number, named))
        });
        assert_eq!(
            merged.collect::<BTreeMap<_, _>>(),
            self.merged_late,
            "{place}"
        );
        let lost = state.alerts.iter().filter_map(|alert| {
            let Subject::Task { task_id } = alert.subject else {
                return None;
            };
            let is_about_them = alert.kind == AlertKind::DuplicatesDropped
                || alert.kind == AlertKind::OptionNotUndone
                    && alert.detail.contains("the work of these");
            let named = named_after(&alert.detail, "the work of these");
            is_about_them.then_some((task_id.0, named))
        });
        assert_eq!(lost.collect::<BTreeMap<_, _>>(), self.lost, "{place}");
        self.assert_the_alerts_name_the_rest(place);
        self.assert_each_old_option_is_undone(place);
        self.assert_what_stays_has_an_alert(place);
        let waits = self.rows.iter().filter(|(_, row)| row.is_unstarted());
        let lost = waits.filter(|(_, row)| row.edges.iter().any(|dep| self.is_lost(*dep)));
        let lost: BTreeSet<u64> = lost.map(|(n, _)| *n).collect();
        assert_eq!(on(AlertKind::DepDropped), lost, "{place}");
        let is_old = |n: &u64| self.rows[n].edges.iter().any(|dep| self.is_old(*dep));
        if lost.iter().any(is_old) {
            self.reached.insert("an edge to an old option was lost");
        }
    }

    /// A row keeps its items covered whatever becomes of it, unless its option was replaced.
    fn assert_what_nobody_covers(&self, place: &str) {
        for goal in &self.goals {
            let mut left = BTreeSet::from([1, 2]);
            let rows = self.rows.values().filter(|row| row.goal == Some(*goal));
            for row in rows.filter(|row| row.how != How::Replaced) {
                left.retain(|item| !row.covers.contains(item));
            }
            let uncovered = self.sim.state.uncovered(GoalId(*goal));
            assert_eq!(uncovered, items(&left), "{place}, GL-{goal}");
        }
    }

    fn assert_the_alerts_name_the_rest(&self, place: &str) {
        for alert in &self.sim.state.alerts {
            let (AlertKind::OptionNotUndone, Subject::Task { task_id }) =
                (alert.kind, &alert.subject)
            else {
                continue;
            };
            let rest: Vec<String> = self.not_undone[&task_id.0]
                .iter()
                .map(|n| format!("T-{n}"))
                .collect();
            let expected = (!rest.is_empty())
                .then(|| format!("The rest of that work is with {}", rest.join(", ")));
            let mut told = alert.detail.split(". ");
            let told = told.find(|it| it.contains("rest of that work"));
            let expected = expected.as_deref();
            assert_eq!(told, expected, "{place}");
        }
    }

    /// `core task drop` and `core task remove-dep` take what ends a wait that nothing else can
    /// end, and an alert names each open pull request of an old option that has no other owner.
    fn assert_what_a_person_can_end(&self, n: u64, row: &Row, place: &str) {
        let state = &self.sim.state;
        if row.repairs.is_none() {
            let answer = state.admit(&drop_task(n));
            let can_drop = self.can_drop(n);
            assert_eq!(
                answer.is_ok(),
                can_drop,
                "{place}, T-{n}: {answer:?}, {row:?}"
            );
        }
        for dep in row.edges.iter().filter(|_| row.is_unstarted()) {
            let answer = state.admit(&remove_dep(n, *dep));
            assert_eq!(answer, Ok(()), "{place}, T-{n}");
        }
        for on in self.waits().get(&n).into_iter().flatten() {
            let Err(refused) = state.admit(&remove_dep(n, *on)) else {
                continue;
            };
            // One that the core still opens a pull request for waits for the core.
            let is_to_wait = refused.0.contains("If the core gives it up");
            if !is_to_wait && refused.0.contains(&format!("`core task drop T-{on} ")) {
                assert_eq!(state.admit(&drop_task(*on)), Ok(()), "{place}: {refused:?}");
            }
        }
        let is_named = row.has_ended() && self.is_old(n);
        for number in row.open_prs() {
            let record = state.landing(&pr(number)).unwrap();
            let is_to_close = record.close_requested().is_some();
            let expected = row.reopened.filter(|it| it.number == number);
            let expected = expected.map_or_else(|| row.has_ended(), |it| it.is_to_close);
            assert_eq!(is_to_close, expected, "{place}, T-{n}, {number}");
            let subject = Subject::Pr { pr: pr(number) };
            let is_told = |kind| {
                let mut alerts = state.alerts.iter();
                alerts.any(|alert| alert.kind == kind && alert.subject == subject)
            };
            let is_unread = self.unread.contains(&number);
            assert_eq!(
                is_told(AlertKind::PrUnreadable),
                is_unread,
                "{place}, T-{n}"
            );
            let is_open_for_good = is_named && !is_unread && !is_to_close;
            assert_eq!(
                is_told(AlertKind::PrStillOpen),
                is_open_for_good,
                "{place}, T-{n}, {number}"
            );
            let is_taken_back = |alert: &Alert| {
                alert.subject == subject && alert.detail.contains("The undo then takes back")
            };
            if state.alerts.iter().any(is_taken_back) {
                let old = self.old_rulings_of(n);
                let is_true = old.iter().all(|ruling| self.is_undone_later(*ruling));
                assert!(is_true, "{place}, T-{n}, {number}");
            }
        }
    }

    /// The core asks for the close of the pull request of a row that ended without a merge.
    /// While the row waits for a person, the alert names what this person can do.
    fn assert_pull_request(&self, n: u64, row: &Row, place: &str) {
        let Some(number) = row.pr else {
            return;
        };
        let record = self.sim.state.landing(&pr(number)).unwrap();
        let has_ended = row.has_ended();
        assert_eq!(
            record.close_requested().is_some(),
            has_ended,
            "{place}, T-{n}"
        );
        let subject = Subject::Pr { pr: pr(number) };
        let told = |kind| {
            let mut alerts = self.sim.state.alerts.iter();
            let told = alerts.find(|alert| alert.kind == kind && alert.subject == subject);
            told.map(|alert| alert.detail.as_str())
        };
        let by_a_drop = format!("`core task drop T-{n} --reason <text>` ends it");
        let is_old = row.how == How::IsStuck && self.never_starts(n);
        let unread = told(AlertKind::PrUnreadable);
        assert_eq!(
            unread.is_some(),
            self.is_out_of_sight(row),
            "{place}, T-{n}"
        );
        if let Some(unread) = unread {
            let is_named = unread.ends_with(&by_a_drop);
            let is_free = !self.is_under_repair(n);
            assert_eq!(is_named, is_old && is_free, "{place}, T-{n}: {unread}");
            let is_named = unread.contains("gives that up");
            let is_at_rest = matches!(
                row.how,
                How::IsStuck | How::WaitsForItsRedesign | How::Waits
            );
            let undoes = is_at_rest && !is_old && self.is_an_undo(n);
            assert_eq!(is_named, undoes && is_free, "{place}, T-{n}: {unread}");
        }
        let told = told(AlertKind::PrRed);
        let is_in_hand = self.is_under_repair(n) || self.waits_for_a_repair(n);
        let expected = match row.how {
            _ if is_in_hand => None,
            How::Waits => Some(format!("because T-{n} is not running")),
            How::IsStuck if row.is_unstuck => None,
            How::IsStuck if is_old && self.is_out_of_sight(row) => Some(by_a_drop),
            How::IsStuck if is_old => Some(format!("on GitHub, and the core then drops T-{n}")),
            How::IsStuck => Some(format!(
                "`core task unstick T-{n} --surgery <S-n> --reason <text>` starts a run of T-{n}"
            )),
            // The question of a redesign names the pull request.
            How::WaitsForItsRedesign
            | How::Runs
            | How::Done
            | How::HandedTo(_)
            | How::DuplicateOf(_)
            | How::DroppedByAPerson
            | How::Replaced
            | How::Withdrawn
            | How::Rests
            | How::LostItsPullRequest => None,
        };
        let is_as_expected = match (told, &expected) {
            (Some(told), Some(end)) => told.ends_with(end),
            (told, end) => told.is_none() && end.is_none(),
        };
        assert!(
            is_as_expected,
            "{place}, T-{n}: {told:?} and not {expected:?}"
        );
    }
}

/// These criteria, as a row names them.
fn items(criteria: &BTreeSet<u64>) -> Vec<ItemId> {
    criteria.iter().map(|n| CriterionId(*n).into()).collect()
}

/// The undos of the boards from here on need each other's decisions more often.
const RINGS_FROM: u64 = 20_000;

/// The rows of the boards from here on have goals.
const GOALS_FROM: u64 = 40_000;

/// A person drops rows after a merge on the boards from here on.
const DROPS_FROM: u64 = 60_000;

/// The first ones, and those on which something rare comes up.
const BOARDS: [u64; 32] = [
    0, 1, 2, 3, 175, 467, 884, 936, 1093, 1300, 4283, 4584, 20_000, 20_001, 20_002, 20_003, 21_119,
    23_257, 40_000, 40_001, 40_002, 40_003, 40_095, 40_308, 40_596, 43_563, 43_856, 60_000, 60_001,
    60_002, 60_003, 61_822,
];

#[test]
fn every_row_stands_as_the_model_says_while_options_replace_each_other() {
    let mut reached = BTreeSet::new();
    for seed in BOARDS {
        let mut walk = Walk::new(seed);
        for step in 0..60 {
            walk.step();
            let place = format!("seed {seed}, step {step}");
            walk.assert_as_the_model_says(&place);
            walk.assert_a_person_can_end_each_old_row(&place);
        }
        walk.come_to_an_end(&format!("seed {seed}"));
        reached.extend(walk.reached);
    }
    assert_eq!(
        reached.into_iter().collect::<Vec<_>>(),
        [
            "a close ended an old row",
            "a close would end an old row",
            "a copy covered what its original did",
            "a copy was copied",
            "a drop would end an old row that was merged elsewhere",
            "a drop would end an old row with a pull request out of sight",
            "a drop would end an old row without a pull request",
            "a duplicate lost its work",
            "a duplicate lost its work with a copy",
            "a duplicate of an undo lost its work",
            "a duplicate was copied",
            "a follow-up ended with its goal",
            "a follow-up ended with its option",
            "a goal was withdrawn before the undo of its work",
            "a part of an undo waited for a decision",
            "a person answered about a row that ended with its option",
            "a person dropped a part of an undo",
            "a person dropped a task that had the undo of another one",
            "a person dropped an undo with a pull request out of sight",
            "a redesign took the work of a row over",
            "a redesigned undo got another option while a row ran with both",
            "a repair came after another one",
            "a repair pushed",
            "a repair ran before the undo that waits for its pull request",
            "a repair started again",
            "a repair waited for a poll that reads its pull request",
            "a ring of three or more was opened",
            "a row ended with its goal",
            "a row waited for an undo",
            "a row was copied",
            "a row with two decisions started",
            "a run of a withdrawn goal had to start again",
            "a run of an old option had to start again",
            "a task was no duplicate of work for an old option",
            "an edge to an old option was lost",
            "an edge went to several rows",
            "an option named a goal that was withdrawn",
            "an option named the goal of its row",
            "an option was undone",
            "an option was undone by another row",
            "an undo did not wait for a pull request out of sight",
            "an undo waited for a pull request that somebody opened again",
            "an undo waited for the old option",
            "an undo was no duplicate of another task",
            "an undo was redesigned",
            "an undo went before another one that waits for it",
            "an undo went before its dep",
            "an unstick of an old row was refused",
            "an unstick started a run",
            "an unstick waited when its option was replaced",
            "another option brought the undo of a dropped row back",
            "another option of a redesign took the work over",
            "the core found a pull request that somebody had opened again",
            "the work of a lost duplicate merged after all",
            "three replacements of one decision",
            "work came too late for one of its two options",
            "work came too late, and a row ran that needs the decision",
            "work of a withdrawn goal was copied as maintenance",
            "work that merged was copied although a person gave up the rest",
        ]
    );
}
