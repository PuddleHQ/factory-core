//! Options that replace each other in any order beside launches, runs that end, die, hand
//! their work on or find a duplicate, drops, new tasks, pull requests that wait for a person,
//! `core task unstick` and a hard STOP (flow 2 §7.1, flow 4 §2). A model says after each event
//! how every row stands, what it waits for and what it ran with. It is written from the tables
//! of the flows and knows neither the state nor the rules. It has no repairs, reviews, holds
//! or redesigns.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const IDS: [&str; 3] = ["D-1", "D-2", "D-3"];

/// A ruling: the place of its decision in `IDS`, and its number.
type Named = BTreeSet<(usize, u32)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Waits,
    Runs,
    /// Its run is over. Its pull request has a check that somebody stopped and waits for a
    /// person, or it has none, as [`Without`] says.
    IsStuck,
    Done,
    HandedTo(u64),
    DuplicateOf(u64),
    DroppedByAPerson,
    Replaced,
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

#[derive(Debug, Clone)]
struct Row {
    how: How,
    made_for: Named,
    ran_with: Named,
    needs: BTreeSet<usize>,
    /// It also needs a decision that nobody answers.
    waits_for_ever: bool,
    edges: BTreeMap<u64, Until>,
    is_follow_up: bool,
    deaths: u32,
    pr: Option<u64>,
    without: Without,
    /// An `unstick` of it waits for the end of the STOP.
    is_unstuck: bool,
}

impl Row {
    fn new(made_for: Named, needs: BTreeSet<usize>, edges: BTreeMap<u64, Until>) -> Self {
        Self {
            how: How::Waits,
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
        }
    }
}

/// The rulings of one decision: the rows that carry each out.
#[derive(Debug, Default)]
struct Known {
    rulings: Vec<Vec<u64>>,
    is_closed: bool,
}

impl Known {
    fn current(&self) -> u32 {
        u32::try_from(self.rulings.len()).unwrap()
    }
}

/// What GitHub shows of a pull request with a check that somebody stopped.
const GONE: &str = "Could not resolve to a PullRequest";

fn shown(number: u64, state: PrState) -> EventBody {
    observed(PrObserved {
        pr: number,
        state,
        merge_commit_sha: (state == PrState::Merged).then(|| "c".repeat(40)),
        ..observation(HEAD, STOPPED)
    })
}

fn merged_elsewhere(number: u64) -> EventBody {
    observed(PrObserved {
        pr: number,
        state: PrState::Merged,
        merge_commit_sha: Some("c".repeat(40)),
        base: "release".into(),
        ..observation(HEAD, STOPPED)
    })
}

fn drop_task(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "nobody needs it".into(),
    })
}

struct Walk {
    sim: Sim,
    dice: Dice,
    decisions: [Known; 3],
    rows: BTreeMap<u64, Row>,
    /// The follow-ups that ended with their option.
    told: BTreeSet<u64>,
    is_stopped: bool,
    prs: u64,
    /// The pull requests that no poll can read any more.
    unread: BTreeSet<u64>,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut sim = Sim::ready();
        let mut host = registration("h1", 40_000, &[]);
        host.resources.ram_mb = 100_000_000;
        host.runtimes = vec![runtime(true, 1_000)];
        sim.input(EventBody::HostRegistered(host));
        for id in IDS {
            sim.input(EventBody::DecisionRaised(DecisionRaised {
                subject: None,
                raised_by: None,
                ..question(id)
            }));
        }
        Self {
            sim,
            dice: Dice(seed),
            decisions: Default::default(),
            rows: BTreeMap::new(),
            told: BTreeSet::new(),
            is_stopped: false,
            prs: 100,
            unread: BTreeSet::new(),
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
        let named = row.made_for.union(&row.ran_with);
        let old = named.filter(|(at, no)| *no < self.decisions[*at].current());
        old.map(|(at, _)| *at).collect()
    }

    fn is_old(&self, n: u64) -> bool {
        !self.old_in(&self.rows[&n]).is_empty()
    }

    /// Where an edge to `n` goes, by the first line of the table that fits. `None` when it
    /// stays.
    fn goes_to(&self, n: u64, until: Until) -> Option<BTreeSet<u64>> {
        let row = &self.rows[&n];
        if let How::HandedTo(to) | How::DuplicateOf(to) = row.how {
            return Some([to].into());
        }
        let old = self.old_in(row);
        let new = old.iter().map(|at| self.decisions[*at].rulings.last());
        let new: BTreeSet<u64> = new.flatten().flatten().copied().collect();
        (until == Until::Done && !new.is_empty()).then_some(new)
    }

    fn is_met(&self, n: u64, until: Until) -> bool {
        match (until, self.rows[&n].how) {
            (Until::Done, how) => how == How::Done && !self.is_old(n),
            (Until::Ended, how) => {
                // The core closes the pull request of a row that ended, and GitHub has not yet.
                let is_open = self.rows[&n].pr.is_some() && how != How::Done;
                !is_open && !matches!(how, How::Waits | How::Runs | How::IsStuck)
            }
        }
    }

    /// `n` and every row that its work went to.
    fn followed_by(&self, n: u64) -> BTreeSet<u64> {
        let mut found = BTreeSet::from([n]);
        let mut open = vec![n];
        while let Some(next) = open.pop() {
            let to = self.goes_to(next, Until::Done).unwrap_or_default();
            open.extend(to.into_iter().filter(|to| found.insert(*to)));
        }
        found
    }

    fn launch(&mut self, n: u64) {
        let current = |at: &usize| (*at, self.decisions[*at].current());
        let now: Named = self.rows[&n].needs.iter().map(current).collect();
        let row = self.rows.get_mut(&n).unwrap();
        row.ran_with.extend(now);
        row.how = How::Runs;
        row.without = Without::Nothing;
    }

    /// Nobody does the work, and nothing changes that.
    fn is_lost(&self, n: u64) -> bool {
        self.is_old(n) || matches!(self.rows[&n].how, How::DroppedByAPerson | How::Replaced)
    }

    /// The first edge of the row that goes elsewhere, and where.
    fn next_move(&self, n: u64) -> Option<(u64, Until, BTreeSet<u64>)> {
        let mut edges = self.rows[&n].edges.iter();
        edges.find_map(|(dep, until)| Some((*dep, *until, self.goes_to(*dep, *until)?)))
    }

    fn settle(&mut self) {
        let mut old = self.rows_that(|how| how == How::Waits);
        old.retain(|n| self.is_old(*n));
        for n in old {
            let row = &self.rows[&n];
            let mut made_for = row.made_for.iter();
            let is_of_the_option = made_for.any(|(at, no)| *no < self.decisions[*at].current());
            let is_told = row.is_follow_up && is_of_the_option;
            self.rows.get_mut(&n).unwrap().how = How::Replaced;
            if is_told {
                self.told.insert(n);
                self.reached.insert("a follow-up ended with its option");
            }
        }
        for n in self.rows_that(|how| how == How::IsStuck) {
            if !self.rows[&n].is_unstuck || self.is_stopped && !self.is_old(n) {
                continue;
            }
            self.rows.get_mut(&n).unwrap().is_unstuck = false;
            if self.is_old(n) {
                self.reached
                    .insert("an unstick waited when its option was replaced");
            } else {
                self.rows.get_mut(&n).unwrap().deaths = 0;
                self.launch(n);
                self.reached.insert("an unstick started a run");
            }
        }
        for n in self.rows_that(|how| how == How::Waits) {
            while let Some((dep, until, to)) = self.next_move(n) {
                if to.len() > 1 {
                    self.reached.insert("an edge went to several rows");
                }
                let edges = &mut self.rows.get_mut(&n).unwrap().edges;
                edges.remove(&dep);
                for to in to {
                    let stays = edges.entry(to).or_insert(until);
                    if until == Until::Done {
                        *stays = Until::Done;
                    }
                }
            }
            let row = &self.rows[&n];
            let mut edges = row.edges.iter();
            if self.is_stopped
                || row.waits_for_ever
                || !edges.all(|(dep, until)| self.is_met(*dep, *until))
            {
                continue;
            }
            // A decision with no ruling yet is in force for nobody.
            if row
                .needs
                .iter()
                .any(|at| self.decisions[*at].current() == 0)
            {
                continue;
            }
            self.launch(n);
        }
    }

    // ---------- the steps ----------

    /// Decision `at` gets an option of its own number: the first one as its default, and a
    /// later one as another default or by an answer.
    fn rule(&mut self, at: usize) {
        if self.decisions[at].is_closed {
            return;
        }
        let id = IDS[at];
        let draft_no = self.decisions[at].current() + 1;
        let first = self.next_row();
        let count = self.dice.below(3);
        let rows: Vec<Value> = (0..count)
            .map(|n| {
                let mut row = entry_row(&format!("r{n}"), if n == 1 { &["r0"] } else { &[] });
                // No two rows change the same file.
                row["footprint"] = json!({"files": [], "area": ""});
                row
            })
            .collect();
        let name = format!("O{draft_no}");
        let options = [option_with_rows(&name, &rows), option("Z", "easy")];
        let decision = self.sim.state.decisions.get_mut(&id.into()).unwrap();
        // As a steer leaves it, which no command does to a default yet.
        if decision.state == DecisionState::Defaulted {
            decision.state = DecisionState::Open;
            decision.drafts_ordered = draft_no;
        }
        self.sim.input(drafted(id, draft_no, &options));
        if draft_no > 1 && self.is_one_in(4) {
            self.sim.input(answered(id, draft_no, &name, Person::User));
            self.decisions[at].is_closed = true;
        } else {
            // The gate has made the first one by itself.
            self.sim.input(defaulted(id, draft_no, &name));
        }
        let made: Vec<u64> = (first..first + count).collect();
        for n in &made {
            let before = made.iter().filter(|_| *n == first + 1).take(1);
            let edges = before.map(|to| (*to, Until::Done)).collect();
            let row = Row::new([(at, draft_no)].into(), [at].into(), edges);
            self.rows.insert(*n, row);
        }
        self.decisions[at].rulings.push(made);
        if draft_no == 4 {
            self.reached.insert("three replacements of one decision");
        }
    }

    fn add(&mut self) {
        let n = self.next_row();
        let mut edges = BTreeMap::new();
        for _ in 0..self.dice.below(3) {
            let rows: Vec<u64> = self.rows.keys().copied().collect();
            let until = if self.is_one_in(4) {
                Until::Ended
            } else {
                Until::Done
            };
            if let Some(dep) = self.pick(&rows) {
                edges.insert(dep, until);
            }
        }
        let needs = self.is_one_in(2).then(|| self.dice.below(3));
        let needs: BTreeSet<usize> = needs
            .map(|at| usize::try_from(at).unwrap())
            .into_iter()
            .collect();
        self.sim.input(EventBody::TaskCreated(TaskCreated {
            deps: edges
                .iter()
                .map(|(dep, until)| Edge {
                    task_id: TaskId(*dep),
                    until: *until,
                })
                .collect(),
            needs: needs.iter().map(|at| IDS[*at].into()).collect(),
            footprint: Footprint::default(),
            ..without_area(n)
        }));
        self.rows.insert(n, Row::new(Named::new(), needs, edges));
    }

    /// The row that came out of `parent` goes on with its options and its needs.
    fn split_off(&mut self, parent: u64, is_follow_up: bool) -> u64 {
        let n = self.next_row();
        let parent = self.rows[&parent].clone();
        let made_for = parent.made_for.union(&parent.ran_with).copied().collect();
        let row = Row {
            waits_for_ever: parent.waits_for_ever || !is_follow_up,
            is_follow_up,
            ..Row::new(made_for, parent.needs, BTreeMap::new())
        };
        self.rows.insert(n, row);
        n
    }

    /// The run of `n` ends with this result, and the core takes it.
    fn report(&mut self, n: u64, mut payload: Value) {
        let run = self.sim.current(n);
        let open = self.rows[&n].pr;
        // A run on an open pull request leaves its head as it was.
        let attested = open.map(|_| {
            let branch = format!("task/T-{n}");
            payload["branch"] = json!({"name": branch, "head_sha": HEAD});
            attestation(&branch, HEAD)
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
                head_sha: HEAD.into(),
            }));
        }
    }

    /// The run of `n` did its work. A row with an open pull request waits for that then.
    fn finish_with(&mut self, n: u64, payload: Value) {
        self.report(n, payload);
        let row = self.rows.get_mut(&n).unwrap();
        row.how = if row.pr.is_some() {
            How::IsStuck
        } else {
            How::Done
        };
    }

    fn end_a_run(&mut self) {
        let runs = self.rows_that(|how| how == How::Runs);
        let Some(n) = self.pick(&runs) else {
            return;
        };
        let run = self.sim.current(n);
        self.sim.start(run);
        let starts_again = self.rows[&n].deaths < knobs::RELAUNCH_MAX;
        match self.dice.below(6) {
            0 => {
                let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
                self.report(n, asks);
                let to = self.split_off(n, false);
                self.rows.get_mut(&n).unwrap().how = How::HandedTo(to);
            }
            1 => {
                let entry = json!({"name": "x", "text": "", "required_tags": [],
                    "footprint": {"files": [], "area": ""}});
                self.finish_with(n, json!({"outcome": "finish", "follow_ups": [entry]}));
                self.split_off(n, true);
            }
            2 => {
                let mut others = self.rows_that(|how| {
                    matches!(
                        how,
                        How::Runs | How::IsStuck | How::Done | How::DuplicateOf(_)
                    )
                });
                others.retain(|of| *of != n);
                let Some(of) = self.pick(&others) else {
                    return;
                };
                let followed_by = self.followed_by(of);
                let is_of_an_old_one = followed_by.iter().any(|of| self.is_old(*of));
                let is_refused = is_of_an_old_one || followed_by.contains(&n);
                if is_refused && !starts_again {
                    return;
                }
                let hold = json!({"reason": "duplicate", "of_task": format!("T-{of}")});
                let payload = worker_payload(&json!({"outcome": "hold", "hold": hold}));
                self.sim.input(result(run, payload, None));
                let is_old = self.is_old(n);
                let row = self.rows.get_mut(&n).unwrap();
                // The new option has the work of an old row, and not the one that it names.
                row.how = if is_old || is_refused {
                    How::Waits
                } else {
                    How::DuplicateOf(of)
                };
                if is_refused && !is_old {
                    row.deaths += 1;
                }
                if is_of_an_old_one && !is_old {
                    self.reached
                        .insert("a task was no duplicate of work for an old option");
                }
            }
            3 if starts_again => {
                self.sim.input(death(run, Cause::InvalidResult));
                let row = self.rows.get_mut(&n).unwrap();
                row.how = How::Waits;
                row.deaths += 1;
                if self.is_old(n) {
                    self.reached
                        .insert("a run of an old option had to start again");
                }
            }
            _ => self.finish_with(n, json!({"outcome": "finish"})),
        }
    }

    fn show(&mut self, number: u64, state: PrState) {
        self.sim.input(shown(number, state));
    }

    /// A run ends with commits that no pull request has yet.
    fn ask_for_a_pull_request(&mut self) {
        let mut runs = self.rows_that(|how| how == How::Runs);
        runs.retain(|n| self.rows[n].pr.is_none());
        let Some(n) = self.pick(&runs) else {
            return;
        };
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
        let is_old = self.is_old(n);
        let row = &self.rows[&n];
        let is_taken = !is_old && !row.is_unstuck && row.without != Without::Opening;
        let answer = admitted(&self.sim.state, &command);
        assert_eq!(answer.is_ok(), is_taken, "T-{n}: {answer:?}");
        // One that is recorded all the same changes nothing.
        self.sim.input(command);
        self.rows.get_mut(&n).unwrap().is_unstuck |= is_taken;
        if is_old {
            self.reached.insert("an unstick of an old row was refused");
        }
    }

    fn is_out_of_sight(&self, row: &Row) -> bool {
        row.pr.is_some_and(|number| self.unread.contains(&number))
    }

    /// A poll no longer reads an open pull request, or reads it again.
    fn lose_sight_of_a_pull_request(&mut self) {
        let mut open: Vec<u64> = self.rows.keys().copied().collect();
        open.retain(|n| self.rows[n].pr.is_some());
        let Some(n) = self.pick(&open) else {
            return;
        };
        let number = self.rows[&n].pr.unwrap();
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

    fn end_a_pull_request(&mut self) {
        let mut stuck = self.rows_that(|how| how == How::IsStuck);
        stuck.retain(|n| self.rows[n].pr.is_some());
        let Some(n) = self.pick(&stuck) else {
            return;
        };
        let number = self.rows[&n].pr.unwrap();
        let is_old = self.is_old(n);
        let end = self.dice.below(8);
        self.sim.input(match end {
            0..=1 => shown(number, PrState::Merged),
            2..=3 => merged_elsewhere(number),
            _ => shown(number, PrState::Closed),
        });
        let row = self.rows.get_mut(&n).unwrap();
        row.pr = None;
        match end {
            0..=1 => row.how = How::Done,
            2..=3 => row.without = Without::MergedElsewhere,
            _ => {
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

    fn drop_a_row(&mut self) {
        let mut ends = self.rows_that(|how| how == How::IsStuck);
        ends.retain(|n| match self.rows[n].without {
            Without::MergedElsewhere => true,
            Without::GivenUp => self.is_old(*n),
            Without::Nothing => self.is_old(*n) && self.is_out_of_sight(&self.rows[n]),
            Without::Opening => false,
        });
        if ends.is_empty() || self.is_one_in(2) {
            ends = self.rows_that(|how| how == How::Waits);
        }
        if let Some(n) = self.pick(&ends) {
            self.sim.input(drop_task(n));
            let row = self.rows.get_mut(&n).unwrap();
            row.how = How::DroppedByAPerson;
            // An unstick that still waits ends with the row.
            row.is_unstuck = false;
        }
    }

    fn rule_on_one(&mut self) {
        let at = usize::try_from(self.dice.below(3)).unwrap();
        self.rule(at);
    }

    fn step(&mut self) {
        match self.dice.below(22) {
            0..=2 => self.rule_on_one(),
            3..=5 => self.add(),
            6 => self.drop_a_row(),
            7..=8 => self.ask_for_a_pull_request(),
            9..=10 => self.unstick(),
            11 => self.end_a_pull_request(),
            12 => self.change_the_stop(),
            13..=14 => self.end_an_opening(),
            15 => self.lose_sight_of_a_pull_request(),
            // No run starts under a STOP, so little ends.
            16..=17 if self.is_stopped => self.unstick(),
            18 if self.is_stopped => self.rule_on_one(),
            _ => self.end_a_run(),
        }
        self.settle();
    }

    // ---------- the core ----------

    /// No old row waits for ever: a person does what the refusal of an `unstick` names, and
    /// that ends the row. One that the core still opens a pull request for waits for the core.
    fn assert_a_person_can_end_each_old_row(&mut self, place: &str) {
        for n in self.rows_that(|how| how == How::IsStuck) {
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
            if self.is_old(n) {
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
            shown(number.parse().unwrap(), PrState::Closed)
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

    fn assert_as_the_model_says(&mut self, place: &str) {
        let state = &self.sim.state;
        assert_eq!(state.tasks.len(), self.rows.len(), "{place}");
        for (n, row) in &self.rows {
            let task = &state.tasks[&TaskId(*n)];
            let how = match &task.state {
                TaskState::Queued { .. } => How::Waits,
                TaskState::Running if state.has_live_attempt(task) => How::Runs,
                TaskState::Running => How::IsStuck,
                TaskState::Done { finished_by } => {
                    finished_by.map_or(How::Done, |to| How::HandedTo(to.0))
                }
                TaskState::Dropped { reason } => match reason {
                    DropReason::User => How::DroppedByAPerson,
                    DropReason::DuplicateOf { task_id } => How::DuplicateOf(task_id.0),
                    DropReason::RulingReplaced { decision_id } => {
                        let old = self.old_in(row);
                        let is_it = |at: &usize| decision_id.0 == IDS[*at];
                        assert!(old.iter().any(is_it), "{place}, T-{n}: {decision_id}");
                        How::Replaced
                    }
                    DropReason::PrClosed
                    | DropReason::Redesign
                    | DropReason::GoalWithdrawn { .. } => unreachable!("{place}, T-{n}"),
                },
                TaskState::Paused { .. } | TaskState::Blocked { .. } => {
                    unreachable!("{place}, T-{n}")
                }
            };
            assert_eq!(how, row.how, "{place}, T-{n}: {row:?}");
            let edges = task.deps.iter().map(|(dep, until)| (dep.0, *until));
            let edges: BTreeMap<u64, Until> = edges.collect();
            assert_eq!(edges, row.edges, "{place}, T-{n}");
            let named = |ruling: &RulingRef| {
                let at = IDS.iter().position(|id| ruling.decision_id.0 == *id);
                (at.unwrap(), ruling.ruling_no)
            };
            let ran_with: Named = task.ran_with.iter().map(named).collect();
            assert_eq!(ran_with, row.ran_with, "{place}, T-{n}");
            assert_eq!(task.unstick.is_some(), row.is_unstuck, "{place}, T-{n}");
            self.assert_pull_request(*n, row, place);
        }
        let on = |kind| -> BTreeSet<u64> {
            let alerts = state.alerts.iter().filter(|alert| alert.kind == kind);
            let on = alerts.map(|alert| {
                let Subject::Task { task_id } = alert.subject else {
                    unreachable!("{place}: {alert:?}");
                };
                task_id.0
            });
            on.collect()
        };
        assert_eq!(on(AlertKind::FollowUpsDropped), self.told, "{place}");
        let waits = self.rows.iter().filter(|(_, row)| row.how == How::Waits);
        let lost = waits.filter(|(_, row)| {
            let mut edges = row.edges.iter();
            edges.any(|(dep, until)| *until == Until::Done && self.is_lost(*dep))
        });
        let lost: BTreeSet<u64> = lost.map(|(n, _)| *n).collect();
        assert_eq!(on(AlertKind::DepDropped), lost, "{place}");
        let is_old = |n: &u64| self.rows[n].edges.keys().any(|dep| self.is_old(*dep));
        if lost.iter().any(is_old) {
            self.reached.insert("an edge to an old option was lost");
        }
    }

    /// The core asks for the close of the pull request of a row that ended without a merge.
    /// While the row waits for a person, the alert names what this person can do.
    fn assert_pull_request(&self, n: u64, row: &Row, place: &str) {
        let Some(number) = row.pr else {
            return;
        };
        let record = self.sim.state.landing(&pr(number)).unwrap();
        let has_ended = !matches!(row.how, How::Waits | How::Runs | How::IsStuck);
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
        let is_old = row.how == How::IsStuck && self.is_old(n);
        let unread = told(AlertKind::PrUnreadable);
        assert_eq!(
            unread.is_some(),
            self.is_out_of_sight(row),
            "{place}, T-{n}"
        );
        if let Some(unread) = unread {
            let is_named = unread.ends_with(&by_a_drop);
            assert_eq!(is_named, is_old, "{place}, T-{n}: {unread}");
        }
        let told = told(AlertKind::PrRed);
        let expected = match row.how {
            How::Waits => Some(format!("because T-{n} is not running")),
            How::IsStuck if row.is_unstuck => None,
            How::IsStuck if is_old && self.is_out_of_sight(row) => Some(by_a_drop),
            How::IsStuck if is_old => Some(format!("on GitHub, and the core then drops T-{n}")),
            How::IsStuck => Some(format!(
                "`core task unstick T-{n} --surgery <S-n> --reason <text>` starts a run of T-{n}"
            )),
            How::Runs
            | How::Done
            | How::HandedTo(_)
            | How::DuplicateOf(_)
            | How::DroppedByAPerson
            | How::Replaced => None,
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

#[test]
fn every_row_stands_as_the_model_says_while_options_replace_each_other() {
    let mut reached = BTreeSet::new();
    for seed in 0..60 {
        let mut walk = Walk::new(seed);
        for step in 0..60 {
            walk.step();
            let place = format!("seed {seed}, step {step}");
            walk.assert_as_the_model_says(&place);
            walk.assert_a_person_can_end_each_old_row(&place);
        }
        reached.extend(walk.reached);
    }
    assert_eq!(
        reached.into_iter().collect::<Vec<_>>(),
        [
            "a close ended an old row",
            "a close would end an old row",
            "a drop would end an old row that was merged elsewhere",
            "a drop would end an old row with a pull request out of sight",
            "a drop would end an old row without a pull request",
            "a follow-up ended with its option",
            "a run of an old option had to start again",
            "a task was no duplicate of work for an old option",
            "an edge to an old option was lost",
            "an edge went to several rows",
            "an unstick of an old row was refused",
            "an unstick started a run",
            "an unstick waited when its option was replaced",
            "three replacements of one decision",
        ]
    );
}
