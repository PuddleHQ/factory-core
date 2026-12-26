//! Tasks that no repair saves, in any order beside persons who push, merge, close, drop,
//! mark and answer, a core that restarts, and STOPs (flow 2 §6, flow 5 §5.3).
//!
//! [`Model`] reads the events alone. It says which rows go on with the work of a task,
//! and the walk compares that with what the core launches, closes and arms.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    clippy::wildcard_enum_match_arm,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::deaths::death_verdict;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::{Attempt, AttemptState, Job, Owner};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const REDESIGN: TaskState = TaskState::Blocked {
    reason: BlockedReason::Redesign,
};

/// Whose work goes on in which rows, by the events alone.
#[derive(Default)]
struct Model {
    /// The task of each redesign.
    about: BTreeMap<DecisionId, TaskId>,
    /// The redesigns that no answer and no close has ended.
    open: BTreeMap<TaskId, DecisionId>,
    rows: BTreeMap<DecisionId, Vec<TaskId>>,
    replaced: BTreeMap<TaskId, Vec<TaskId>>,
    /// What each row waited for when it was made.
    deps: BTreeMap<TaskId, Vec<TaskId>>,
    /// The answers that it needed then.
    needs: BTreeMap<TaskId, Vec<DecisionId>>,
    dropped_by_a_person: BTreeSet<TaskId>,
    /// The pull request that each task linked last.
    linked_last: BTreeMap<TaskId, u64>,
    /// Those that a close took from their task.
    unlinked: BTreeSet<u64>,
}

impl Model {
    fn reads(&mut self, event: &EventBody) {
        match event {
            EventBody::DecisionRaised(raised) if raised.source == DecisionSource::Redesign => {
                let Some(DecisionSubject::Task { task_id }) = &raised.subject else {
                    panic!("a redesign of no task: {raised:?}");
                };
                assert!(!self.replaced.contains_key(task_id), "{task_id} has ended");
                let id = raised.decision_id.clone();
                let earlier = self.open.insert(*task_id, id.clone());
                assert_eq!(earlier, None, "two redesigns of {task_id} at a time");
                self.about.insert(id, *task_id);
            }
            EventBody::DecisionClosed(closed) => {
                self.open.retain(|_, id| *id != closed.decision_id);
            }
            EventBody::TaskCreated(made) => {
                let deps = made.deps.iter().map(|edge| edge.task_id).collect();
                self.deps.insert(made.task_id, deps);
                self.needs.insert(made.task_id, made.needs.clone());
                if let TaskSource::Decision { decision_id, .. } = &made.source {
                    let rows = self.rows.entry(decision_id.clone()).or_default();
                    rows.push(made.task_id);
                }
            }
            EventBody::TaskDropRequested(dropped) => {
                self.dropped_by_a_person.insert(dropped.task_id);
                self.open.remove(&dropped.task_id);
            }
            EventBody::TaskPrLinked(link) => {
                self.linked_last.insert(link.task_id, link.number);
                self.unlinked.remove(&link.number);
            }
            EventBody::TaskPrUnlinked(link) => {
                self.unlinked.insert(link.number);
            }
            EventBody::TaskStateChanged(change) => self.changes(change),
            _ => {}
        }
    }

    fn changes(&mut self, change: &TaskStateChanged) {
        let task_id = change.task_id;
        let TaskState::Done { finished_by } = change.to else {
            return;
        };
        let asked = self.open.remove(&task_id);
        if change.cause != TransitionCause::FinishedBy || !self.rows_of(asked.as_ref()) {
            return;
        }
        let rows = self.rows[&asked.unwrap()].clone();
        assert_eq!(finished_by, rows.first().copied(), "{task_id}");
        let earlier = self.replaced.insert(task_id, rows);
        assert_eq!(earlier, None, "{task_id} is replaced twice");
    }

    fn rows_of(&self, decision: Option<&DecisionId>) -> bool {
        decision.is_some_and(|id| self.rows.contains_key(id))
    }

    /// The rows that carry the work of a task now: itself, or those that took its place.
    fn carriers(&self, task_id: TaskId) -> BTreeSet<TaskId> {
        self.replaced.get(&task_id).map_or_else(
            || BTreeSet::from([task_id]),
            |rows| rows.iter().flat_map(|row| self.carriers(*row)).collect(),
        )
    }

    /// Whether a row waits for another one, by what each was made with.
    fn waits_for(&self, row: TaskId, other: TaskId) -> bool {
        let mut seen = BTreeSet::from([row]);
        let mut next = vec![row];
        while let Some(row) = next.pop() {
            for dep in self.deps.get(&row).into_iter().flatten() {
                let carriers = self.carriers(*dep).into_iter();
                next.extend(carriers.filter(|carrier| seen.insert(*carrier)));
            }
        }
        row != other && seen.contains(&other)
    }
}

/// A pull request as GitHub has it.
struct Pull {
    number: u64,
    task_id: TaskId,
    head: String,
    /// The last push was that of a person.
    is_a_push: bool,
    ci: Conclusion,
    state: PrState,
    closed_by_the_core: bool,
}

struct Walk {
    sim: Sim,
    dice: Dice,
    model: Model,
    pulls: Vec<Pull>,
    pushes: usize,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    /// T-2 waits for T-1, T-3 for both, and T-4 for nobody.
    fn new(seed: u64, defaults_apply: bool) -> Self {
        let mut sim = Sim::ready_with(config_with_complex(None));
        sim.defaults_apply = defaults_apply;
        let mut walk = Self {
            sim,
            dice: Dice(seed),
            model: Model::default(),
            pulls: Vec::new(),
            pushes: 0,
            reached: BTreeSet::new(),
        };
        walk.input(host());
        for (n, deps) in [(1, &[][..]), (2, &[1]), (3, &[1, 2]), (4, &[])] {
            let row = TaskCreated {
                deps: deps.iter().map(|dep| Edge::done(TaskId(*dep))).collect(),
                ..without_area(n)
            };
            walk.input(EventBody::TaskCreated(row));
        }
        walk
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> Option<T> {
        let below = u64::try_from(from.len()).unwrap();
        (below > 0).then(|| from[usize::try_from(self.dice.below(below)).unwrap()].clone())
    }

    fn new_head(&mut self) -> String {
        self.pushes += 1;
        format!("{:040}", self.pushes)
    }

    fn input(&mut self, body: EventBody) {
        self.model.reads(&body);
        let decisions = self.sim.input(body);
        self.follows(&decisions);
    }

    fn command(&mut self, what: &'static str, body: EventBody) {
        if admitted(&self.sim.state, &body).is_ok() {
            self.reached.insert(what);
            self.input(body);
        }
    }

    /// Reads what the core decided, and holds each decision against the model.
    fn follows(&mut self, decisions: &[EventBody]) {
        for decision in decisions {
            if let EventBody::DecisionDefaulted(defaulted) = decision
                && let Some(task_id) = self.model.about.get(&defaulted.decision_id)
            {
                let known = |pull: &&Pull| {
                    let record = self.sim.state.landing(&pr(pull.number));
                    record.is_some_and(|it| it.is_open() && it.head_sha == pull.head)
                };
                let is_reopened = |pull: &Pull| self.model.unlinked.contains(&pull.number);
                let is_of_a_person = |pull: &Pull| pull.is_a_push || is_reopened(pull);
                let of_a_person = self
                    .open_pulls(*task_id)
                    .filter(known)
                    .find(|it| is_of_a_person(it));
                assert!(of_a_person.is_none(), "{defaulted:?}");
                self.reached.insert("a default that replaces a task");
            }
            self.model.reads(decision);
            match decision {
                EventBody::AttemptCreated(run) => self.launches(run),
                EventBody::LanderArmRequested(arm) => {
                    let of = self.pull(arm.pr.number).task_id;
                    assert!(!self.model.open.contains_key(&of), "{of} waits: {arm:?}");
                    assert!(
                        !self.model.replaced.contains_key(&of),
                        "{of} ended: {arm:?}"
                    );
                }
                EventBody::DecisionRaised(raised) if raised.raised_by.is_none() => {
                    let question = raised.question.as_str();
                    self.reached
                        .insert(if question.contains("without a result") {
                            "a redesign for the deaths of the runs"
                        } else if question.contains("no repair helped") {
                            "a redesign after two investigators"
                        } else {
                            "a redesign that an investigator asks for"
                        });
                }
                EventBody::DecisionClosed(closed) => {
                    self.reached.insert(match closed.closed_as {
                        ClosedAs::OriginalDropped => "a question whose task a person dropped",
                        ClosedAs::OriginalDone => "a question whose task a person merged",
                        ClosedAs::Superseded { .. } | ClosedAs::RulingReplaced => {
                            panic!("{closed:?}")
                        }
                    });
                }
                _ => {}
            }
        }
    }

    /// No run works on a task that waits for its redesign, on its pull request, or on
    /// what waits for the rows that took a place.
    fn launches(&mut self, run: &AttemptCreated) {
        let state = &self.sim.state;
        let Some(task_id) = state.jobs[&run.at.job_id].task_id() else {
            return;
        };
        let row = &state.tasks[&task_id];
        assert!(!self.model.open.contains_key(&task_id), "{task_id} waits");
        assert!(
            !self.model.replaced.contains_key(&task_id),
            "{task_id} ended"
        );
        if let Some(fix) = &row.fix_of {
            let of = self.pull(fix.pr).task_id;
            assert!(!self.model.open.contains_key(&of), "a repair of {of}");
        }
        if run.reason == AttemptReason::Unstick {
            return;
        }
        for id in &self.model.needs[&task_id] {
            let has_an_answer = state.decisions[id].in_force().is_some();
            assert!(has_an_answer, "{task_id} runs without an answer to {id}");
        }
        for dep in self.model.deps[&task_id].clone() {
            let is_replaced = self.model.replaced.contains_key(&dep);
            for carrier in self.model.carriers(dep) {
                let is_done = state.tasks[&carrier].state == DONE;
                let waits = self.model.waits_for(carrier, task_id);
                assert!(
                    is_done || waits,
                    "{task_id} runs before {carrier} for {dep}"
                );
            }
            if is_replaced {
                self.reached.insert("a row that waited for a replaced task");
            }
        }
    }

    fn pull(&self, number: u64) -> &Pull {
        let mut pulls = self.pulls.iter();
        pulls.find(|pull| pull.number == number).unwrap()
    }

    fn pull_mut(&mut self, number: u64) -> &mut Pull {
        let mut pulls = self.pulls.iter_mut();
        pulls.find(|pull| pull.number == number).unwrap()
    }

    fn open_pulls(&self, task_id: TaskId) -> impl Iterator<Item = &Pull> {
        let of_it = move |pull: &&Pull| pull.task_id == task_id && pull.state == PrState::Open;
        self.pulls.iter().filter(of_it)
    }

    /// The pull requests that the core still polls.
    fn numbers(&self) -> Vec<u64> {
        let is_open = |pull: &&Pull| {
            let record = self.sim.state.landing(&pr(pull.number));
            pull.state == PrState::Open || record.is_some_and(state::LandingRecord::is_open)
        };
        let open = self.pulls.iter().filter(is_open);
        open.map(|pull| pull.number).collect()
    }

    // ---------- the runs ----------

    fn live(&self) -> Vec<AttemptRef> {
        let live = self.sim.state.live_attempts();
        live.map(|(job, attempt): (&Job, &Attempt)| at(job.job_id.0, attempt.no))
            .collect()
    }

    /// Some run ends. `is_good` lets it do what a person hopes for.
    fn ends(&mut self, at: AttemptRef, is_good: bool) {
        if self.sim.attempt_state(at) == AttemptState::Assigned {
            self.sim.start(at);
        }
        self.sim.input(turn(at, 1));
        self.sim.advance(Span::secs(1));
        let job = self.sim.state.jobs[&at.job_id].clone();
        let of = if job.task_id().is_some() { 5 } else { 12 };
        let is_lost = !is_good && self.dice.below(of) < 2;
        if is_lost {
            return self.input(death(at, Cause::InvalidResult));
        }
        match &job.owner {
            Owner::Task { task_id, .. } => {
                let row = &self.sim.state.tasks[task_id];
                match (row.kind, row.fix_of.clone()) {
                    (TaskKind::Investigator, Some(fix)) => self.looks_at_a_head(at, fix.pr),
                    (_, Some(fix)) => self.a_repair_ends(at, fix.pr, is_good),
                    (_, None) => self.a_worker_ends(at, *task_id, is_good),
                }
            }
            Owner::Own { job, .. } => {
                if let Some(draft) = job.work.draft() {
                    let about = self.model.about[&draft.decision_id];
                    let entry = self.entry(about, is_good);
                    self.input(drafter_result(at, &entry));
                } else if job.work.judged_draft().is_some() {
                    let said = self.pick(&["agree", "disagree", "unsure"]).unwrap();
                    let rated = self.pick(&["easy", "moderate", "fundamental"]).unwrap();
                    self.input(judge_result(at, &verdict(said, rated)));
                } else if let Some(deaths) = job.work.deaths().copied() {
                    let blamed = if is_good { 9 } else { self.dice.below(4) };
                    let blamed = usize::try_from(blamed).unwrap();
                    let found = death_verdict(&self.sim, deaths.job_id.0, blamed);
                    self.input(result(at, found, None));
                }
            }
        }
    }

    fn a_worker_ends(&mut self, at: AttemptRef, task_id: TaskId, is_good: bool) {
        let has_none = self.open_pulls(task_id).next().is_none();
        if has_none && (is_good || self.dice.below(5) == 0) {
            let nothing_left = worker_payload(&json!({"outcome": "finish"}));
            return self.input(result(at, nothing_left, None));
        }
        let head = self.new_head();
        let branch = format!("task/{task_id}");
        let payload = json!({"outcome": "finish", "branch": {"name": branch, "head_sha": head}});
        let read = Some(attestation(&branch, &head));
        let number = self.open_pulls(task_id).next().map(|pull| pull.number);
        if let Some(number) = number {
            self.a_run_pushed(number, &head, is_good);
        }
        self.input(result(at, worker_payload(&payload), read));
        self.effects(&head);
    }

    fn a_run_pushed(&mut self, number: u64, head: &str, is_good: bool) {
        let is_red = !is_good && self.dice.below(8) > 0;
        let pull = self.pull_mut(number);
        head.clone_into(&mut pull.head);
        pull.is_a_push = false;
        pull.ci = if is_red {
            Conclusion::Failure
        } else {
            Conclusion::Success
        };
    }

    fn a_repair_ends(&mut self, at: AttemptRef, number: u64, is_good: bool) {
        let head = self.new_head();
        self.a_run_pushed(number, &head, is_good);
        let branch = format!("task/{}", self.pull(number).task_id);
        self.input(fixer_pushed(at, &branch, &head));
        self.poll(number);
    }

    /// The investigator leaves the branch as it is.
    fn looks_at_a_head(&mut self, at: AttemptRef, number: u64) {
        let mut payload = if self.dice.below(4) == 0 {
            red::redesign()
        } else {
            red::plan("fixer")
        };
        let pull = self.pull(number);
        let (head, branch) = (pull.head.clone(), format!("task/{}", pull.task_id));
        payload["branch"] = json!({"name": branch, "head_sha": head});
        let read = Some(attestation(&branch, &head));
        self.input(result(at, red::red_finding(&payload, &head), read));
    }

    /// One to three rows. Now and then one of them waits for a task of the board.
    fn entry(&mut self, about: TaskId, is_good: bool) -> Value {
        let grades = ["easy", "easy", "moderate", "fundamental"];
        let options = ["A", "B"].map(|id| {
            let many = if is_good { 1 } else { 1 + self.dice.below(3) };
            let rows: Vec<Value> = (1..=many)
                .map(|n| {
                    let earlier = format!("r{}", n - 1);
                    let mut deps = Vec::new();
                    if n > 1 && self.dice.below(2) == 0 {
                        deps.push(earlier.as_str());
                    }
                    let other = format!("T-{}", 1 + self.dice.below(4));
                    if self.dice.below(6) == 0 && other != about.to_string() {
                        deps.push(other.as_str());
                    }
                    row_of(&format!("r{n}"), &deps)
                })
                .collect();
            full_option(id, self.pick(&grades).unwrap(), &rows)
        });
        json!({"entry": entry_of(&options)})
    }

    // ---------- GitHub ----------

    /// `ci` passes on a new commit of the integration branch.
    fn main_is_green(&mut self) {
        let head_sha = self.new_head();
        self.input(EventBody::GhBranchRunObserved(BranchRunObserved {
            repo: REPO.into(),
            branch: "main".into(),
            head_sha,
            workflow: "ci".into(),
            conclusion: Conclusion::Success,
            run_id: self.pushes as u64,
        }));
    }

    fn poll(&mut self, number: u64) {
        let pull = self.pull(number);
        let mut shown = seen(number, &pull.head);
        shown.state = pull.state;
        shown.checks[0].conclusion = Some(pull.ci);
        shown.observed_at = self.sim.clock;
        self.input(observed(shown));
    }

    /// Each effect that the core owes GitHub happens. `head` is that of a branch that has
    /// no pull request yet.
    fn effects(&mut self, head: &str) {
        for intent in self.sim.state.outbox() {
            match intent {
                Intent::OpenPr { task_id, .. } => self.opens(task_id, head),
                Intent::Arm { pr, head_sha } => {
                    let number = pr.number;
                    self.input(EventBody::LanderArmed(LanderArm { pr, head_sha }));
                    let pull = self.pull_mut(number);
                    if pull.state == PrState::Open && pull.ci == Conclusion::Success {
                        pull.state = PrState::Merged;
                        self.reached.insert("a merge");
                    }
                    self.poll(number);
                }
                Intent::ClosePr(close) => {
                    let pull = self.pull_mut(close.number);
                    let is_merged = pull.state == PrState::Merged;
                    let is_a_push = pull.is_a_push;
                    if !is_merged {
                        pull.state = PrState::Closed;
                        pull.closed_by_the_core = true;
                    }
                    let head_sha = pull.head.clone();
                    self.input(EventBody::PrClosed(PrClosed {
                        close: PrClose { head_sha, ..close },
                        merge_commit_sha: is_merged.then(|| "abc".into()),
                    }));
                    self.reached.insert(match (is_merged, is_a_push) {
                        (true, _) => "a merge before the close",
                        (false, true) => "a close of what a person pushed",
                        (false, false) => "a close",
                    });
                }
                _ => {}
            }
        }
    }

    fn opens(&mut self, task_id: TaskId, head: &str) {
        let open = self.open_pulls(task_id).next().map(|pull| pull.number);
        let number = open.unwrap_or_else(|| {
            let number = 100 + u64::try_from(self.pulls.len()).unwrap();
            self.pulls.push(Pull {
                number,
                task_id,
                head: head.to_owned(),
                is_a_push: false,
                ci: Conclusion::Failure,
                state: PrState::Open,
                closed_by_the_core: false,
            });
            number
        });
        let head_sha = self.pull(number).head.clone();
        self.input(EventBody::PrOpened(PrReadBack {
            task_id,
            repo: REPO.into(),
            number,
            head_sha,
        }));
    }

    // ---------- persons ----------

    fn a_person_acts_on_github(&mut self) {
        let which = self.dice.below(4);
        let waits = |pull: &&Pull| which == 0 || self.model.open.contains_key(&pull.task_id);
        let numbers = if which < 2 {
            let of_these = self.pulls.iter().filter(waits);
            of_these.map(|pull| pull.number).collect()
        } else {
            self.numbers()
        };
        let Some(number) = self.pick(&numbers) else {
            return;
        };
        match (self.pull(number).state, self.dice.below(8)) {
            (PrState::Open, 0) => self.pull_mut(number).state = PrState::Merged,
            (PrState::Open, 1..=2) => {
                self.pull_mut(number).state = PrState::Closed;
                self.is_seen_or_not(number);
                if self.dice.below(2) == 0 {
                    self.a_person_opens_again(number);
                }
            }
            (PrState::Open, 3..=5) => self.a_person_pushes(number),
            (PrState::Closed, 0..=4) => {
                self.a_person_opens_again(number);
                if self.dice.below(3) == 0 {
                    self.a_person_pushes(number);
                }
            }
            _ => {}
        }
        self.is_seen_or_not(number);
    }

    /// The core does not see all of it at once.
    fn is_seen_or_not(&mut self, number: u64) {
        if self.dice.below(3) > 0 {
            self.poll(number);
        }
    }

    fn a_person_pushes(&mut self, number: u64) {
        let head = self.new_head();
        let ci = self.pick(&[Conclusion::Success, Conclusion::Failure]);
        let pull = self.pull_mut(number);
        pull.head = head;
        pull.is_a_push = true;
        pull.ci = ci.unwrap();
    }

    fn a_person_opens_again(&mut self, number: u64) {
        let pull = self.pull_mut(number);
        pull.state = PrState::Open;
        pull.closed_by_the_core = false;
        self.reached
            .insert("a pull request that a person opens again");
    }

    fn a_person_decides(&mut self) {
        let ids: Vec<DecisionId> = self.sim.state.decisions.keys().cloned().collect();
        let Some(id) = self.pick(&ids) else {
            return;
        };
        let newest = self.sim.state.decisions[&id].newest_draft();
        let newest = newest.map_or(1, |(draft_no, _)| draft_no);
        let by = self.pick(&[Person::User, Person::Driver]).unwrap();
        match self.dice.below(7) {
            0..=3 => {
                let option = self.pick(&["A", "B"]).unwrap();
                self.command("an answer", answered(&id.0, newest, option, by));
            }
            4 => {
                let marked = marked(&id.0, "x", by);
                self.command("a mark", EventBody::DecisionMarkedFundamental(marked));
            }
            5 => self.command("a new draft", redraft(&id.0)),
            _ => self.command("a withdrawal", withdrawn(&id.0)),
        }
    }

    /// A new row that needs the answer to an open redesign too.
    fn a_person_adds_a_row(&mut self) {
        let open: Vec<DecisionId> = self.model.open.values().cloned().collect();
        let Some(id) = self.pick(&open) else {
            return;
        };
        let row = TaskCreated {
            needs: vec![id],
            ..without_area(self.sim.state.next_task_id().0)
        };
        self.input(EventBody::TaskCreated(row));
        self.reached.insert("a second row that needs an answer");
    }

    fn a_person_moves_a_row(&mut self) {
        let rows: Vec<TaskId> = self.sim.state.tasks.keys().copied().collect();
        let waits: Vec<TaskId> = self.model.open.keys().copied().collect();
        let of = if self.dice.below(2) == 0 && !waits.is_empty() {
            waits
        } else {
            rows
        };
        let task_id = self.pick(&of).unwrap();
        let reason = "x".to_owned();
        if self.dice.below(3) == 0 {
            let dropped = TaskDropRequested { task_id, reason };
            self.command("a drop", EventBody::TaskDropRequested(dropped));
        } else {
            let unstuck = EventBody::TaskUnstuck(TaskUnstuck {
                task_id,
                reason,
                surgery_id: None,
            });
            let waits = self.sim.task_state(task_id.0) == REDESIGN;
            let is_refused = admitted(&self.sim.state, &unstuck).is_err();
            assert!(!waits || is_refused, "a run of {task_id}, which waits");
            self.command("a run that a person starts", unstuck);
        }
    }

    // ---------- the walk ----------

    fn step(&mut self) {
        let is_full = self.sim.state.tasks.len() > 60;
        match self.dice.below(32) {
            0..=17 if !is_full => {
                if let Some(at) = self.pick(&self.live()) {
                    self.ends(at, false);
                }
            }
            18..=19 => {
                let numbers = self.numbers();
                for number in numbers {
                    self.poll(number);
                }
                self.main_is_green();
            }
            20..=21 => self.a_person_acts_on_github(),
            22..=23 => self.a_person_decides(),
            24 => self.a_person_moves_a_row(),
            25 => {
                let scope = self.pick(&[StopScope::Hard, StopScope::Repairs]).unwrap();
                let until = self.sim.clock + Span::hours(1);
                let reason = "look first".into();
                let stop = StopSet {
                    scope,
                    until,
                    reason,
                };
                self.command("a STOP", EventBody::StopSet(stop));
            }
            26 => self.stops_end(),
            27 => {
                assert_eq!(fold(&self.sim.log), self.sim.state);
                let decisions = self.sim.boot(config_with_complex(None));
                self.follows(&decisions);
                self.input(host());
                self.reached.insert("a restart");
            }
            28..=29 => self.effects(HEAD),
            30 if !is_full => self.a_person_adds_a_row(),
            _ => self.time_passes(),
        }
        self.check();
    }

    fn stops_end(&mut self) {
        for scope in [StopScope::Hard, StopScope::Repairs] {
            self.command(
                "the end of a STOP",
                EventBody::StopCleared(StopCleared { scope }),
            );
        }
    }

    fn time_passes(&mut self) {
        self.sim.advance(Span::secs(20));
        self.input(EventBody::HostHeartbeat(HostHeartbeat {
            host_id: "h1".into(),
            load: HostLoad::default(),
            runtimes: vec![runtime(true, 1_000)],
        }));
    }

    fn is_told(&self, kind: AlertKind, number: u64) -> bool {
        let subject = Subject::Pr { pr: pr(number) };
        let mut alerts = self.sim.state.alerts.iter();
        alerts.any(|alert| alert.kind == kind && alert.subject == subject)
    }

    fn check(&mut self) {
        let state = &self.sim.state;
        for (task_id, id) in &self.model.open {
            let row = &state.tasks[task_id];
            assert_eq!(row.state, REDESIGN, "{task_id} waits for {id}");
            assert!(row.needs.contains(id), "{row:?}");
            let state_of = |number: u64| state.landing(&pr(number)).unwrap().state;
            let last = self.model.linked_last.get(task_id).copied();
            let is_merged = last.is_some_and(|number| state_of(number) == LandingState::Merged);
            let has_an_open_one = self.pulls.iter().any(|pull| {
                let record = state.landing(&pr(pull.number));
                pull.task_id == *task_id && record.is_some_and(state::LandingRecord::is_open)
            });
            assert!(
                !is_merged || has_an_open_one,
                "{task_id} waits, and {last:?} merged"
            );
        }
        for row in state.tasks.values().filter(|row| row.state == REDESIGN) {
            let id = &self.model.open[&row.task_id];
            let decision = &state.decisions[id];
            assert!(!decision.is_closed(), "{} waits for nobody", row.task_id);
            assert!(is_at_work(state, decision), "{id} waits in silence");
            let of_it = |fix: &&state::Task| {
                let number = fix.fix_of.as_ref().map(|fix| fix.pr);
                let of = number.map(|number| self.pull(number).task_id);
                of == Some(row.task_id) && !fix.state.is_terminal()
            };
            assert_eq!(state.tasks.values().filter(of_it).count(), 0);
        }
        let is_reopened = |pull: &Pull| self.model.unlinked.contains(&pull.number);
        let of_a_person = |pull: &&Pull| pull.is_a_push || is_reopened(pull);
        for pull in self.pulls.iter().filter(of_a_person) {
            let record = state.landing(&pr(pull.number)).unwrap();
            let is_known = record.head_sha == pull.head;
            let waits = self.model.open.contains_key(&pull.task_id);
            let carriers = self.model.carriers(pull.task_id);
            let goes_on = |id: &TaskId| !state.tasks[id].state.is_terminal();
            let has_new_rows = self.model.replaced.contains_key(&pull.task_id);
            let is_lost = pull.closed_by_the_core
                && has_new_rows
                && self.model.replaced[&pull.task_id].iter().any(goes_on);
            let is_told = self.is_told(AlertKind::PrPushed, pull.number);
            if is_known && ((waits && record.is_open()) || is_lost) {
                assert!(
                    is_told,
                    "nobody hears of the head of {record:?}: {carriers:?}"
                );
            }
        }
    }

    /// Persons and runs do what each question and each alert asks. Then all work is
    /// done, but for what a person dropped.
    fn all_goes_well(&mut self) {
        self.stops_end();
        for _ in 0..400 {
            let rows = self.sim.state.tasks.values();
            let left: Vec<TaskId> = rows
                .filter(|row| !row.state.is_terminal())
                .map(|row| row.task_id)
                .collect();
            if left.is_empty() {
                return;
            }
            for at in self.live() {
                // The end of another one can have ended it.
                if self.live().contains(&at) {
                    self.ends(at, true);
                }
            }
            self.effects(HEAD);
            self.answers_all();
            for task_id in left {
                self.helps(task_id);
            }
            for number in self.numbers() {
                self.pull_mut(number).ci = Conclusion::Success;
                self.poll(number);
            }
            self.effects(HEAD);
            self.main_is_green();
            self.time_passes();
            self.check();
        }
        let state = &self.sim.state;
        let rows = state.tasks.values().filter(|row| !row.state.is_terminal());
        let left: Vec<String> = rows
            .map(|row| {
                let records = row.prs.iter().filter_map(|pr| state.landing(pr));
                let landing: Vec<_> = records.map(|it| (it.state, &it.refusal)).collect();
                let (id, held) = (row.task_id, &row.held);
                format!("{id}: {:?}, held {held:?}, {landing:?}", row.state)
            })
            .collect();
        panic!("rows that wait for ever: {left:#?}\n{:#?}", state.alerts);
    }

    fn answers_all(&mut self) {
        let decisions = self.sim.state.decisions.values();
        let open: Vec<(DecisionId, Option<u32>)> = decisions
            .filter(|it| !it.is_closed() && it.in_force().is_none())
            .map(|it| {
                let newest = it.newest_draft().map(|(draft_no, _)| draft_no);
                (it.asked.decision_id.clone(), newest)
            })
            .collect();
        for (id, newest) in open {
            let command = match newest {
                Some(draft_no) => answered(&id.0, draft_no, "A", Person::User),
                None => redraft(&id.0),
            };
            self.command("an answer", command);
        }
    }

    /// A person does what the alert on a task says.
    fn helps(&mut self, task_id: TaskId) {
        let state = &self.sim.state;
        let row = &state.tasks[&task_id];
        let is_told = |kind| {
            let subject = Subject::Task { task_id };
            let mut alerts = state.alerts.iter();
            alerts.any(|alert| alert.kind == kind && alert.subject == subject)
        };
        let reason = "x".to_owned();
        if is_told(AlertKind::DepDropped) {
            let dropped = TaskDropRequested { task_id, reason };
            return self.command("a drop", EventBody::TaskDropRequested(dropped));
        }
        let is_capped = matches!(row.state, TaskState::Blocked { .. }) && row.state != REDESIGN;
        let refused: Vec<u64> = self
            .open_pulls(task_id)
            .filter(|pull| {
                let kinds = [AlertKind::PrRefused, AlertKind::PrRed];
                kinds.iter().any(|kind| self.is_told(*kind, pull.number))
            })
            .map(|pull| pull.number)
            .collect();
        for number in &refused {
            self.pull_mut(*number).state = PrState::Merged;
            self.poll(*number);
        }
        if is_capped && refused.is_empty() {
            let unstuck = TaskUnstuck {
                task_id,
                reason,
                surgery_id: None,
            };
            self.command(
                "a run that a person starts",
                EventBody::TaskUnstuck(unstuck),
            );
        }
    }

    /// Each row that carries the work of a task of the board did it, or a person dropped
    /// that row.
    fn nothing_is_lost(&self) {
        for n in 1..=4 {
            for carrier in self.model.carriers(TaskId(n)) {
                let state = &self.sim.state.tasks[&carrier].state;
                let is_dropped = self.model.dropped_by_a_person.contains(&carrier);
                assert!(
                    *state == DONE || is_dropped,
                    "the work of T-{n} ended with {carrier}: {state:?}"
                );
            }
        }
    }
}

const DONE: TaskState = TaskState::Done { finished_by: None };

fn host() -> EventBody {
    let mut host = registration("h1", 40_000, &[]);
    host.resources.ram_mb = 100_000_000;
    host.resources.disk_gb_free = 1_000_000;
    host.resources.disk_gb_total = 1_000_000;
    host.runtimes = vec![runtime(true, 1_000)];
    EventBody::HostRegistered(host)
}

/// Whether a job works on the decision, or a person can answer it or was told.
fn is_at_work(state: &State, decision: &Decision) -> bool {
    let id = &decision.asked.decision_id;
    let mut jobs = state.jobs.values();
    let has_a_job = jobs.any(|job| {
        let Owner::Own { job: taskless, .. } = &job.owner else {
            return false;
        };
        let work = &taskless.work;
        let subject = work.draft().or_else(|| work.judged_draft());
        job.state == JobState::Active && subject.is_some_and(|draft| draft.decision_id == *id)
    });
    let is_told = state.alerts.iter().any(|alert| {
        let decision_id = id.clone();
        alert.subject == Subject::Decision { decision_id }
    });
    let newest = decision.newest_draft().map(|(draft_no, _)| draft_no);
    has_a_job || is_told || newest == Some(decision.drafts_ordered)
}

fn walks(seeds: Range<u64>, defaults_apply: bool) -> BTreeSet<&'static str> {
    let mut reached = BTreeSet::new();
    for seed in seeds {
        let mut walk = Walk::new(seed, defaults_apply);
        for _ in 0..220 {
            walk.step();
        }
        assert_eq!(fold(&walk.sim.log), walk.sim.state);
        walk.all_goes_well();
        walk.nothing_is_lost();
        walk.sim.assert_no_launch_under_a_hard_stop();
        if defaults_apply == knobs::DEFAULTS_APPLY {
            walk.sim.assert_replays();
        }
        reached.append(&mut walk.reached);
    }
    reached
}

const REACHED: [&str; 20] = [
    "a STOP",
    "a close",
    "a close of what a person pushed",
    "a drop",
    "a mark",
    "a merge",
    "a merge before the close",
    "a new draft",
    "a pull request that a person opens again",
    "a question whose task a person dropped",
    "a question whose task a person merged",
    "a redesign after two investigators",
    "a redesign for the deaths of the runs",
    "a redesign that an investigator asks for",
    "a restart",
    "a row that waited for a replaced task",
    "a run that a person starts",
    "a second row that needs an answer",
    "an answer",
    "the end of a STOP",
];

#[test]
fn no_work_is_lost_while_each_redesign_waits_for_a_person() {
    assert_eq!(walks(81_040..81_070, false), BTreeSet::from(REACHED));
}

#[test]
fn no_work_is_lost_while_the_core_follows_what_is_easily_undone() {
    let mut expected = BTreeSet::from(REACHED);
    expected.insert("a default that replaces a task");
    assert_eq!(walks(81_130..81_170, true), expected);
}
