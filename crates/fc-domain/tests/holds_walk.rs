//! Holds in any order beside answers, marks, redrafts, withdrawals, runs that die, tasks
//! that end or hand their work on, a STOP and a core that restarts (flow 2 §2 and §8). A
//! model says after each event which task each decision waits for, and which drafts were
//! ordered.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::{AttemptState, Job, Owner};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const IDS: [&str; 3] = ["D-1", "D-2", "D-3"];
const PEOPLE: [Person; 2] = [Person::User, Person::Driver];

fn config_with_frontier() -> CoreConfig {
    let mut config = config_with_complex(None);
    let frontier = config.tiers[&Tier::Complex].clone();
    config.tiers.insert(Tier::Frontier, frontier);
    config
}

fn host() -> EventBody {
    let mut host = registration("h1", 40_000, &[]);
    host.resources.ram_mb = 100_000_000;
    host.runtimes = vec![runtime(true, 1_000)];
    EventBody::HostRegistered(host)
}

/// What the model knows of a decision, by the words of the flow.
#[derive(Debug, Clone, Default)]
struct Known {
    /// Who ordered each draft after the first one, if anybody did.
    orders: Vec<Option<Person>>,
    held_until: Option<u64>,
    /// Who asked for the hold that lasts.
    asked_by: Option<Person>,
    /// The task that its question named, until the first draft is in.
    named: Option<u64>,
    is_closed: bool,
}

struct Walk {
    sim: Sim,
    dice: Dice,
    known: BTreeMap<&'static str, Known>,
    /// The holds of a pass end before its defaults apply, so these were not in force yet.
    defaulted_now: BTreeSet<String>,
    reached: BTreeMap<&'static str, u32>,
}

impl Walk {
    fn new(seed: u64, defaults_apply: bool) -> Self {
        let mut sim = Sim::ready_with(config_with_frontier());
        sim.defaults_apply = defaults_apply;
        sim.input(host());
        let mut walk = Self {
            sim,
            dice: Dice(seed),
            known: BTreeMap::new(),
            defaulted_now: BTreeSet::new(),
            reached: BTreeMap::new(),
        };
        for n in 1..=4 {
            walk.sim.input(a_row(n, &[], &[]));
        }
        for id in IDS {
            let named = (walk.dice.below(4) == 0).then(|| 1 + walk.dice.below(4));
            walk.sim.input(EventBody::DecisionRaised(DecisionRaised {
                held_until: named.map(TaskId),
                ..question(id)
            }));
            let known = Known {
                named,
                ..Known::default()
            };
            walk.known.insert(id, known);
        }
        walk
    }

    fn saw(&mut self, what: &'static str) {
        *self.reached.entry(what).or_default() += 1;
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        let below = u64::try_from(from.len()).unwrap();
        from[usize::try_from(self.dice.below(below)).unwrap()].clone()
    }

    fn decision(&self, id: &str) -> &Decision {
        &self.sim.state.decisions[&id.into()]
    }

    // ---------- the model ----------

    fn is_over(&self, n: u64) -> bool {
        matches!(
            self.sim.task_state(n),
            TaskState::Done { .. } | TaskState::Dropped { .. }
        )
    }

    /// The task that does the work of T-`n` in the end, and `None` when each names
    /// another one for ever.
    fn last(&self, n: u64) -> Option<u64> {
        let mut at = n;
        for _ in 0..=self.sim.state.tasks.len() {
            at = match self.sim.task_state(at) {
                TaskState::Done {
                    finished_by: Some(to),
                }
                | TaskState::Dropped {
                    reason: DropReason::DuplicateOf { task_id: to },
                } => to.0,
                TaskState::Done { finished_by: None }
                | TaskState::Dropped {
                    reason:
                        DropReason::User
                        | DropReason::PrClosed
                        | DropReason::Redesign
                        | DropReason::RulingReplaced { .. }
                        | DropReason::GoalWithdrawn { .. },
                }
                | TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. } => return Some(at),
            };
        }
        None
    }

    /// Whether T-`n` can go on only after an answer to `id`, by a search without memory
    /// that is as deep as there are tasks.
    fn stands_behind(&self, n: u64, id: &str, depth: usize) -> bool {
        if depth == 0 || self.is_over(n) {
            return false;
        }
        let row = &self.sim.state.tasks[&TaskId(n)];
        let by_a_task = row
            .deps
            .keys()
            .any(|dep| self.stands_behind(dep.0, id, depth - 1));
        by_a_task
            || row.needs.iter().any(|need| {
                let need = self.sim.state.needed_decision(need).unwrap();
                let of_it = need.asked.decision_id.0.as_str();
                (need.in_force().is_none() || self.defaulted_now.contains(of_it))
                    && (of_it == id
                        || self.known[of_it]
                            .held_until
                            .is_some_and(|until| self.stands_behind(until, id, depth - 1)))
            })
    }

    fn waits_for(&self, n: u64, id: &str) -> bool {
        self.stands_behind(n, id, self.sim.state.tasks.len() + 1)
    }

    /// Ends or moves the holds whose task is over or waits for the decision.
    fn settle(&mut self) {
        while let Some(id) = IDS.into_iter().find(|id| self.moves(id)) {
            let until = self.known[id].held_until.unwrap();
            let last = self.last(until);
            let is_behind = last.is_some_and(|last| self.waits_for(last, id));
            let is_done = last.is_some_and(|last| {
                self.sim.task_state(last) == TaskState::Done { finished_by: None }
            });
            let known = self.known.get_mut(id).unwrap();
            if last.is_some_and(|last| last != until) && !is_behind {
                known.held_until = last;
                self.saw("a hold moves");
                continue;
            }
            known.held_until = None;
            if is_behind {
                self.saw("a circle opens it");
            } else if is_done {
                known.orders.push(known.asked_by);
                self.saw("a task that is done orders a draft");
            } else {
                self.saw("a task that is dropped opens it");
            }
        }
    }

    fn moves(&self, id: &str) -> bool {
        let known = &self.known[id];
        known.held_until.is_some_and(|until| {
            !known.is_closed && (self.is_over(until) || self.waits_for(until, id))
        })
    }

    /// The job of the newest draft that was ordered.
    fn newest_drafter(&self, id: &str) -> Option<&Job> {
        let draft_no = 1 + u32::try_from(self.known[id].orders.len()).unwrap();
        let mut jobs = self.sim.state.jobs.values();
        jobs.find(|job| {
            let Owner::Own { job: taskless, .. } = &job.owner else {
                return false;
            };
            let draft = taskless.work.draft();
            draft.is_some_and(|it| it.decision_id.0 == id && it.draft_no == draft_no)
        })
    }

    /// Whether the newest draft is still to come, and nothing went wrong with it.
    fn is_to_come(&self, id: &str) -> bool {
        let draft_no = 1 + u32::try_from(self.known[id].orders.len()).unwrap();
        let has_failed = self
            .newest_drafter(id)
            .is_some_and(|job| job.state == JobState::Failed);
        !self.decision(id).drafts.contains_key(&draft_no) && !has_failed
    }

    fn is_the_users_order(&self, id: &str) -> bool {
        self.known[id].orders.last() == Some(&Some(Person::User)) && self.is_to_come(id)
    }

    fn takes_a_hold(&self, id: &str, by: Person) -> bool {
        let decision = self.decision(id);
        !self.known[id].is_closed
            && self.known[id].held_until.is_none()
            && !decision.drafts.is_empty()
            && decision.ruling.is_none()
            && (by == Person::User || !self.is_the_users_order(id))
    }

    fn takes_a_redraft(&self, id: &str, by: Person) -> bool {
        let decision = self.decision(id);
        let has_to_wait =
            self.is_to_come(id) && (decision.drafts.is_empty() || self.is_the_users_order(id));
        !self.known[id].is_closed
            && self.known[id].held_until.is_none()
            && decision.state != DecisionState::Defaulted
            && !(by == Person::Driver && has_to_wait)
    }

    // ---------- the events ----------

    /// Records an input, and holds what it led to to the model.
    fn input(&mut self, body: EventBody) {
        let decisions = self.sim.input(body);
        for body in &decisions {
            if let EventBody::DecisionPosted(posted) = body {
                let known = self.known.get_mut(posted.decision_id.0.as_str()).unwrap();
                if let Some(named) = known.named.take() {
                    known.held_until = Some(named);
                    known.asked_by = None;
                    self.saw("a question comes with a hold");
                }
            } else if let EventBody::DecisionClosed(closed) = body {
                let known = self.known.get_mut(closed.decision_id.0.as_str()).unwrap();
                known.is_closed = true;
                self.saw("a duplicate");
            } else if let EventBody::DecisionDefaulted(defaulted) = body {
                let id = defaulted.decision_id.0.clone();
                self.defaulted_now.insert(id);
                self.saw("a default");
            }
        }
        self.settle();
        self.defaulted_now.clear();
        self.check();
    }

    fn check(&mut self) {
        for id in IDS {
            let known = self.known[id].clone();
            let decision = self.decision(id);
            assert_eq!(decision.is_closed(), known.is_closed, "{id}");
            if known.is_closed {
                continue;
            }
            let held = if let DecisionState::Held { until } = decision.state {
                Some(until.0)
            } else {
                None
            };
            assert_eq!(held, known.held_until, "{id}");
            assert_eq!(
                decision.drafts_ordered,
                1 + u32::try_from(known.orders.len()).unwrap(),
                "{id}"
            );
            let orders = known.orders.iter().zip(2..);
            let ordered: BTreeMap<u32, Person> = orders
                .filter_map(|(by, no)| by.map(|by| (no, by)))
                .collect();
            assert_eq!(decision.ordered_by, ordered, "{id}");
            let lasting = decision.holds.iter().filter(|hold| hold.released.is_none());
            assert_eq!(lasting.count(), usize::from(held.is_some()), "{id}");
            self.saw(self.whose_turn(id));
        }
    }

    /// What a decision waits for: a task that can go on, a job, or a person who can see
    /// that.
    fn whose_turn(&self, id: &str) -> &'static str {
        if self.known[id].held_until.is_some() {
            return "a decision waits for a task";
        }
        if self.is_to_come(id) {
            let is_at_work = |job: &Job| job.state == JobState::Active;
            assert!(self.newest_drafter(id).is_some_and(is_at_work), "{id}");
            return "a decision waits for its drafter";
        }
        let has_failed = self
            .newest_drafter(id)
            .is_some_and(|job| job.state == JobState::Failed);
        if has_failed {
            let of_it = Subject::Decision {
                decision_id: id.into(),
            };
            let mut alerts = self.sim.state.alerts.iter();
            let alert = alerts
                .find(|it| it.kind == AlertKind::DecisionDraftFailed && it.subject == of_it)
                .unwrap_or_else(|| panic!("nobody hears of the draft of {id}"));
            let way = format!("run `core decision redraft {id}`");
            assert!(alert.detail.contains(&way), "{}", alert.detail);
            return "a person is told of a drafter that failed";
        }
        "a decision waits for its answer"
    }

    fn a_command(&mut self) {
        let id = self.pick(&IDS);
        let by = self.pick(&PEOPLE);
        let decision_id: DecisionId = id.into();
        match self.dice.below(12) {
            0..=2 => {
                let command = EventBody::DecisionSteered(DecisionSteered {
                    decision_id,
                    proposal: words("why not?"),
                    by,
                });
                let next = self.sim.state.next_task_id().0;
                let decision = self.decision(id);
                if decision.state == DecisionState::Open && decision.ruling.is_some() {
                    self.saw("a default that a mark stopped takes no hold");
                }
                if self.is_taken(&command, self.takes_a_hold(id, by)) {
                    self.is_held(id, by, next);
                    self.input(command);
                    self.saw("a steer");
                }
            }
            3..=6 => {
                let rows: Vec<TaskId> = self.sim.state.tasks.keys().copied().collect();
                let until = self.pick(&rows);
                let command = EventBody::DecisionDeferred(DecisionDeferred {
                    decision_id,
                    until,
                    by,
                });
                let is_behind = self.waits_for(until.0, id);
                let can_wait = !self.is_over(until.0) && !is_behind;
                if self.takes_a_hold(id, by) && is_behind {
                    self.saw("a circle is refused");
                }
                if self.is_taken(&command, self.takes_a_hold(id, by) && can_wait) {
                    self.is_held(id, by, until.0);
                    self.input(command);
                    self.saw("a deferral");
                }
            }
            7 => {
                let command =
                    EventBody::DecisionRedraftRequested(DecisionRedraft { decision_id, by });
                if self.is_taken(&command, self.takes_a_redraft(id, by)) {
                    let known = self.known.get_mut(id).unwrap();
                    known.orders.push(Some(by));
                    self.input(command);
                }
            }
            8 => {
                let command = EventBody::DecisionMarkedFundamental(marked(id, "x", by));
                if self.sim.state.admit(&command).is_ok() {
                    self.input(command);
                }
            }
            9 if self.dice.below(3) == 0 => self.the_user_answers(id),
            10 if self.dice.below(4) == 0 => {
                let command = withdrawn(id);
                if self.sim.state.admit(&command).is_ok() {
                    self.known.get_mut(id).unwrap().is_closed = true;
                    self.input(command);
                }
            }
            _ => {}
        }
    }

    fn the_user_answers(&mut self, id: &'static str) {
        let decision = self.decision(id);
        let newest = decision.newest_draft().map(|(draft_no, _)| draft_no);
        let ruled = decision.ruling.as_ref().map(|it| it.option_id.0.clone());
        let option = ruled.unwrap_or_else(|| "A".to_owned());
        let command = answered(id, newest.unwrap_or(1), &option, Person::User);
        let can_be = newest.is_some() && !self.known[id].is_closed;
        if self.is_taken(&command, can_be) {
            if self.known[id].held_until.is_some() {
                self.saw("a held decision is answered");
            }
            self.known.get_mut(id).unwrap().is_closed = true;
            self.input(command);
        }
    }

    fn is_held(&mut self, id: &'static str, by: Person, until: u64) {
        let known = self.known.get_mut(id).unwrap();
        known.held_until = Some(until);
        known.asked_by = Some(by);
    }

    fn is_taken(&self, command: &EventBody, expected: bool) -> bool {
        let verdict = self.sim.state.admit(command);
        assert_eq!(verdict.is_ok(), expected, "{command:?}: {verdict:?}");
        expected
    }

    /// A task that no host can take comes, with things that it waits for.
    fn a_row_comes(&mut self) {
        let next = self.sim.state.next_task_id().0;
        if next > 16 {
            return;
        }
        let rows: Vec<u64> = (1..next).collect();
        let deps = [(); 2].map(|()| self.pick(&rows));
        let deps = &deps[..usize::try_from(self.dice.below(3)).unwrap()];
        let needs: Vec<&str> = (self.dice.below(3) != 0)
            .then(|| self.pick(&IDS))
            .into_iter()
            .collect();
        self.input(a_row(next, deps, &needs));
    }

    fn a_row_ends(&mut self) {
        let rows: Vec<u64> = self.sim.state.tasks.keys().map(|id| id.0).collect();
        let open: Vec<u64> = rows.iter().copied().filter(|n| !self.is_over(*n)).collect();
        if open.is_empty() {
            return;
        }
        let n = self.pick(&open);
        let other = TaskId(self.pick(&rows));
        let to = match self.dice.below(5) {
            0 | 1 if other.0 != n => TaskState::Done {
                finished_by: Some(other),
            },
            2 if other.0 != n => TaskState::Dropped {
                reason: DropReason::DuplicateOf { task_id: other },
            },
            3 => TaskState::Dropped {
                reason: DropReason::User,
            },
            _ => TaskState::Done { finished_by: None },
        };
        let from = self.sim.task_state(n);
        self.input(changed(n, from, to, TransitionCause::Hold));
    }

    /// Some run starts, dies or brings its result.
    fn a_run_goes_on(&mut self) {
        let runs: Vec<(AttemptRef, JobId)> = self
            .sim
            .state
            .live_attempts()
            .map(|(job, attempt)| (at(job.job_id.0, attempt.no), job.job_id))
            .collect();
        if runs.is_empty() {
            return;
        }
        let (at, job_id) = self.pick(&runs);
        if self.sim.attempt_state(at) == AttemptState::Assigned {
            self.sim.start(at);
        }
        if self.dice.below(3) == 0 {
            self.input(death(at, Cause::InvalidResult));
            return;
        }
        let job = self.sim.state.jobs[&job_id].clone();
        let Owner::Own { job: taskless, .. } = &job.owner else {
            let findings = json!({"schema": "research/1", "kind": "research",
                "payload": {"findings": "It can be done."}, "brief_final": brief_final()});
            self.input(result(at, findings, None));
            return;
        };
        if taskless.work.draft().is_some() {
            let entry = self.entry();
            self.input(drafter_result(at, &entry));
        } else if taskless.work.judged_draft().is_some() {
            let said = self.pick(&["agree", "agree", "disagree"]);
            self.input(judge_result(at, &verdict(said, "moderate")));
        } else {
            self.input(death(at, Cause::InvalidResult));
        }
    }

    fn entry(&mut self) -> Value {
        if self.dice.below(12) == 0 {
            return json!({"duplicate_of": self.pick(&IDS)});
        }
        let options = ["A", "B"].map(|id| {
            let grade = self.pick(&["easy", "moderate", "moderate", "fundamental"]);
            full_option(id, grade, &[])
        });
        json!({"entry": entry_of(&options)})
    }

    fn a_restart(&mut self) {
        self.sim.state = fold(&self.sim.log);
        self.sim.boot(config_with_frontier());
        self.input(host());
    }

    fn step(&mut self) {
        match self.dice.below(20) {
            0..=6 => self.a_run_goes_on(),
            7..=13 => self.a_command(),
            14..=15 => self.a_row_comes(),
            16..=17 => self.a_row_ends(),
            18 if self.dice.below(3) == 0 => self.a_restart(),
            18 => {
                let until = self.sim.clock + Span::hours(1);
                self.input(EventBody::StopSet(StopSet {
                    scope: StopScope::Hard,
                    until,
                    reason: "look first".into(),
                }));
            }
            _ => self.input(EventBody::StopCleared(StopCleared {
                scope: StopScope::Hard,
            })),
        }
    }
}

/// A row that no host can take.
fn a_row(n: u64, deps: &[u64], needs: &[&str]) -> EventBody {
    let deps: BTreeSet<u64> = deps.iter().copied().collect();
    EventBody::TaskCreated(TaskCreated {
        required_tags: ["mars".to_owned()].into(),
        deps: deps.into_iter().map(|n| Edge::done(TaskId(n))).collect(),
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        ..without_area(n)
    })
}

fn walks(defaults_apply: bool) -> BTreeSet<&'static str> {
    let mut reached: BTreeMap<&str, u32> = BTreeMap::new();
    for seed in 0..150 {
        let mut walk = Walk::new(seed, defaults_apply);
        for _ in 0..90 {
            walk.step();
        }
        assert_eq!(fold(&walk.sim.log), walk.sim.state);
        walk.sim.assert_no_launch_under_a_hard_stop();
        for (what, times) in walk.reached {
            *reached.entry(what).or_default() += times;
        }
    }
    assert!(reached.values().all(|times| *times >= 5), "{reached:?}");
    reached.into_keys().collect()
}

const REACHED: [&str; 14] = [
    "a circle is refused",
    "a circle opens it",
    "a decision waits for a task",
    "a decision waits for its answer",
    "a decision waits for its drafter",
    "a deferral",
    "a duplicate",
    "a held decision is answered",
    "a hold moves",
    "a person is told of a drafter that failed",
    "a question comes with a hold",
    "a steer",
    "a task that is done orders a draft",
    "a task that is dropped opens it",
];

#[test]
fn each_hold_ends_as_the_model_says_while_every_decision_waits_for_a_person() {
    assert_eq!(walks(false), BTreeSet::from(REACHED));
}

#[test]
fn each_hold_ends_as_the_model_says_while_defaults_apply() {
    let mut expected = BTreeSet::from(REACHED);
    expected.extend(["a default", "a default that a mark stopped takes no hold"]);
    assert_eq!(walks(true), expected);
}
