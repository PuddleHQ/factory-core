//! Holds in any order beside answers, marks, redrafts, withdrawals, runs that die, tasks
//! that end or hand their work on, goals that move between milestones or go, milestones that
//! end, a STOP and a core that restarts (flow 2 §2 and §8). A model says after each event which
//! task each decision waits for, which drafts were ordered, and which decisions each goal
//! waits for.

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::goals::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::goal::{GoalState, MilestoneState};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::state::{AttemptState, Job, Owner};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const IDS: [&str; 3] = ["D-1", "D-2", "D-3"];
const PEOPLE: [Person; 2] = [Person::User, Person::Driver];
/// GL-1 to GL-4. The boards start with GL-4 in M-1, and the others in the milestone of their
/// number.
const GOALS: [u64; 4] = [1, 2, 3, 4];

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
        for n in 1..=3 {
            walk.sim
                .input(EventBody::MilestoneCreated(milestone(n, None)));
        }
        for n in GOALS {
            let of = if n == 4 { 1 } else { n };
            walk.sim
                .input(EventBody::GoalCreated(goal(n, of, &["it works"])));
        }
        for n in 1..=4 {
            let goal = walk.some_goal();
            walk.sim.input(a_row(n, goal, &[], &[]));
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

    /// An open goal, or none.
    fn some_goal(&mut self) -> Option<u64> {
        let of = self.pick(&GOALS);
        let is_open = self.sim.state.goals[&GoalId(of)].state == GoalState::Open;
        (is_open && self.dice.below(2) == 0).then_some(of)
    }

    /// Whether the question of the decision has no answer yet.
    fn is_unsettled(&self, decision: &Decision) -> bool {
        let is_new = self.defaulted_now.contains(&decision.asked.decision_id.0);
        !decision.is_closed() && (decision.in_force().is_none() || is_new)
    }

    /// The decisions about GL-`goal`: a row of it asked, or needs one, whatever became of the
    /// row.
    fn all_about(&self, goal: u64) -> BTreeMap<&str, &Decision> {
        let goal = Some(GoalId(goal));
        let state = &self.sim.state;
        let decisions = IDS.into_iter().filter(|id| {
            let subject = self.decision(id).asked.subject.as_ref();
            let asked = subject
                .is_some_and(|DecisionSubject::Task { task_id }| state.tasks[task_id].goal == goal);
            let mut rows = state.tasks.values().filter(|row| row.goal == goal);
            asked || rows.any(|row| row.needs.contains(&(*id).into()))
        });
        let last = decisions.filter_map(|id| state.needed_decision(&id.into()));
        last.map(|it| (it.asked.decision_id.0.as_str(), it))
            .collect()
    }

    /// The decisions that GL-`goal` waits for.
    fn asked_about(&self, goal: u64) -> BTreeSet<String> {
        let mut about = self.all_about(goal);
        about.retain(|_, decision| self.is_unsettled(decision));
        about.into_keys().map(ToOwned::to_owned).collect()
    }

    /// The place of the milestone of the goal, while its rows wait for it.
    fn awaited(&self, goal: GoalId) -> Option<usize> {
        let of = self.sim.state.goals[&goal].milestone;
        let mut milestones = self.sim.state.milestones.iter().enumerate();
        let (place, milestone) = milestones.find(|(_, it)| it.milestone_id == of)?;
        (milestone.state == MilestoneState::Pending).then_some(place)
    }

    /// The first milestone that cannot end before an answer to `id`, when these tasks cannot
    /// go on before it either.
    fn first_held(&self, id: &str, behind: &BTreeSet<u64>) -> Option<usize> {
        let state = &self.sim.state;
        let mut milestones = state.milestones.iter();
        milestones.position(|milestone| {
            let mut goals = state.goals.values().filter(|goal| {
                goal.milestone == milestone.milestone_id && goal.state == GoalState::Open
            });
            milestone.state != MilestoneState::Done
                && goals.any(|goal| {
                    let mut rows = behind.iter().map(|n| &state.tasks[&TaskId(*n)]);
                    rows.any(|row| row.goal == Some(goal.goal_id))
                        || self.asked_about(goal.goal_id.0).iter().any(|about| {
                            let until = self.known[about.as_str()].held_until;
                            about == id || until.is_some_and(|until| behind.contains(&until))
                        })
                })
        })
    }

    /// The tasks that can go on only after an answer to `id`. It starts with none, and adds
    /// those that wait for what it has, until there are no more.
    fn all_behind(&self, id: &str) -> BTreeSet<u64> {
        let mut behind = BTreeSet::new();
        loop {
            let first = self.first_held(id, &behind);
            let rows = self.sim.state.tasks.values();
            let more = rows.filter(|row| {
                let by_a_task = row.deps.keys().any(|dep| behind.contains(&dep.0));
                let by_a_need = row.needs.iter().any(|need| {
                    let need = self.sim.state.needed_decision(need).unwrap();
                    let of_it = need.asked.decision_id.0.as_str();
                    let until = self.known[of_it].held_until;
                    self.is_unsettled(need)
                        && (of_it == id || until.is_some_and(|until| behind.contains(&until)))
                });
                let awaited = row.goal.and_then(|goal| self.awaited(goal));
                let by_a_milestone = matches!(row.state, TaskState::Queued { .. })
                    && awaited.is_some_and(|place| first.is_some_and(|first| first < place));
                !self.is_over(row.task_id.0) && (by_a_task || by_a_need || by_a_milestone)
            });
            let more: BTreeSet<u64> = more.map(|row| row.task_id.0).collect();
            if more.is_subset(&behind) {
                return behind;
            }
            behind.extend(more);
        }
    }

    fn waits_for(&self, n: u64, id: &str) -> bool {
        self.all_behind(id).contains(&n)
    }

    /// Whether a task that looks into a proposal for the decision would be of a goal whose
    /// milestone never starts before the answer.
    fn never_looks(&self, id: &str) -> bool {
        let Some(DecisionSubject::Task { task_id }) = &self.decision(id).asked.subject else {
            return false;
        };
        let goal = self.sim.state.tasks[task_id].goal;
        let goal = goal.filter(|goal| self.sim.state.goals[goal].state == GoalState::Open);
        let awaited = goal.and_then(|goal| self.awaited(goal));
        let first = self.first_held(id, &self.all_behind(id));
        awaited.is_some_and(|place| first.is_some_and(|first| first < place))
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
                self.note_a_milestone(until, "a circle over a milestone opens it");
            } else if is_done {
                known.orders.push(known.asked_by);
                self.saw("a task that is done orders a draft");
            } else {
                self.saw("a task that is dropped opens it");
            }
        }
    }

    /// Notes a wait of T-`n` that comes from its milestone and from nothing else.
    fn note_a_milestone(&mut self, n: u64, what: &'static str) {
        let row = &self.sim.state.tasks[&TaskId(n)];
        let awaited = row.goal.and_then(|goal| self.awaited(goal));
        if awaited.is_some() && row.deps.is_empty() && row.needs.is_empty() {
            self.saw(what);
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
        for n in GOALS {
            let waits_for = self.sim.state.goal_waits_for(GoalId(n));
            let waits_for: BTreeSet<String> =
                waits_for.map(|it| it.asked.decision_id.0.clone()).collect();
            assert_eq!(waits_for, self.asked_about(n), "GL-{n}");
            let mut can_change = self.all_about(n);
            can_change.retain(|_, decision| !decision.is_closed());
            let needs = self.sim.state.needs_of_a_planned_row(GoalId(n));
            let needs: Vec<&str> = needs.iter().map(|need| need.0.as_str()).collect();
            assert_eq!(needs, can_change.into_keys().collect::<Vec<_>>(), "GL-{n}");
            if !waits_for.is_empty() {
                self.saw("a goal waits for a decision");
            }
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
                let never_looks = self.never_looks(id);
                if self.takes_a_hold(id, by) && never_looks {
                    self.saw("a steer behind a milestone is refused");
                }
                if self.is_taken(&command, self.takes_a_hold(id, by) && !never_looks) {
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
                    self.note_a_milestone(until.0, "a circle over a milestone is refused");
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
        let goal = self.some_goal();
        self.input(a_row(next, goal, deps, &needs));
    }

    /// A goal goes to another milestone or is withdrawn, or the first milestone ends.
    fn a_plan_changes(&mut self) {
        let n = self.pick(&GOALS);
        let command = match self.dice.below(12) {
            0 => goal_withdrawn(n),
            1 => {
                let mut milestones = self.sim.state.milestones.iter();
                let active = milestones.find(|it| it.state == MilestoneState::Active);
                let Some(active) = active.map(|it| it.milestone_id.0) else {
                    return;
                };
                self.saw("a milestone ends");
                self.input(milestone_done(active));
                return;
            }
            _ => EventBody::GoalChanged(GoalChanged {
                milestone: Some(MilestoneId(1 + self.dice.below(3))),
                ..goal_changed(n)
            }),
        };
        if self.sim.state.admit(&command).is_ok() {
            self.saw("a goal moves or goes");
            self.input(command);
        }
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
        match self.dice.below(21) {
            20 => self.a_plan_changes(),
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
fn a_row(n: u64, goal: Option<u64>, deps: &[u64], needs: &[&str]) -> EventBody {
    let deps: BTreeSet<u64> = deps.iter().copied().collect();
    EventBody::TaskCreated(TaskCreated {
        required_tags: ["mars".to_owned()].into(),
        goal: goal.map(GoalId),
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

const REACHED: [&str; 20] = [
    "a circle is refused",
    "a circle opens it",
    "a circle over a milestone is refused",
    "a circle over a milestone opens it",
    "a decision waits for a task",
    "a decision waits for its answer",
    "a decision waits for its drafter",
    "a deferral",
    "a duplicate",
    "a goal moves or goes",
    "a goal waits for a decision",
    "a held decision is answered",
    "a hold moves",
    "a milestone ends",
    "a person is told of a drafter that failed",
    "a question comes with a hold",
    "a steer",
    "a steer behind a milestone is refused",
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
