//! Questions in any order beside runs that die, a core that restarts, a STOP,
//! repairs, and a person who answers, marks, withdraws and drops (flow 2 §3). At
//! no moment does a question wait for nobody.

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
use fc_domain::state::{AttemptState, Owner, Task};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const HARD: StopScope = StopScope::Hard;

fn host() -> EventBody {
    let mut host = registration("h1", 40_000, &[]);
    host.resources.ram_mb = 100_000_000;
    host.resources.disk_gb_free = 1_000_000;
    host.resources.disk_gb_total = 1_000_000;
    host.runtimes = vec![runtime(true, 1_000)];
    EventBody::HostRegistered(host)
}

fn heartbeat_with_room() -> EventBody {
    EventBody::HostHeartbeat(HostHeartbeat {
        host_id: "h1".into(),
        load: HostLoad::default(),
        runtimes: vec![runtime(true, 1_000)],
    })
}

struct Walk {
    sim: Sim,
    dice: Dice,
    reached: BTreeSet<&'static str>,
}

impl Walk {
    fn new(seed: u64, defaults_apply: bool) -> Self {
        let mut sim = Sim::ready_with(config_with_complex(None));
        sim.defaults_apply = defaults_apply;
        sim.input(host());
        for n in 1..=2 {
            sim.input(EventBody::TaskCreated(without_area(n)));
        }
        Self {
            sim,
            dice: Dice(seed),
            reached: BTreeSet::new(),
        }
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> Option<T> {
        let below = u64::try_from(from.len()).unwrap();
        (below > 0).then(|| from[usize::try_from(self.dice.below(below)).unwrap()].clone())
    }

    /// Records an input. What it launched follows an option in force.
    fn input(&mut self, body: EventBody) {
        let decisions = self.sim.input(body);
        let state = &self.sim.state;
        for decision in &decisions {
            let EventBody::AttemptCreated(run) = decision else {
                continue;
            };
            if run.reason == AttemptReason::Unstick {
                continue;
            }
            if let Some(task_id) = state.jobs[&run.at.job_id].task_id() {
                let row = &state.tasks[&task_id];
                assert_eq!(
                    unmet(state, row),
                    [],
                    "{task_id} runs on no option in force"
                );
                if !row.needs.is_empty() {
                    self.reached.insert("a row starts on an option in force");
                    if row.source == TaskSource::Fix {
                        self.reached.insert("a repair starts on an option in force");
                    }
                }
            }
        }
        for decision in &decisions {
            if let EventBody::ResultRefused(refused) = decision {
                if refused.refusal == ResultRefusal::QuestionCap {
                    self.reached.insert("too many questions");
                } else if refused.refusal == ResultRefusal::UnusableDecision {
                    self.reached.insert("a name that stands for nothing");
                }
            } else if let EventBody::DecisionDefaulted(_) = decision {
                self.reached.insert("a default");
            } else if let EventBody::DecisionClosed(_) = decision {
                self.reached.insert("a duplicate");
            }
        }
    }

    /// A question or the names of decisions, some of which stand for nothing.
    fn names(&mut self, keys: &[&str]) -> Vec<String> {
        let ids = self.sim.state.decisions.keys().map(|id| id.0.clone());
        let keys = keys.iter().map(|key| (*key).to_owned());
        let mut known: Vec<String> = ids.chain(keys).collect();
        if self.dice.below(8) == 0 {
            known = vec!["D-99".into(), "q9".into()];
        }
        let count = self.dice.below(3);
        (0..count).filter_map(|_| self.pick(&known)).collect()
    }

    fn worker_ends(&mut self, at: AttemptRef, row: &Task) {
        let asks = self.dice.below(5);
        let keys = ["a", "b", "c", "d"];
        let keys = &keys[..usize::try_from(asks).unwrap()];
        let questions: Vec<Value> = keys.iter().map(|key| asked(key)).collect();
        let parts = usize::try_from(self.dice.below(3)).unwrap();
        let has_room = self.sim.state.tasks.len() < 24;
        let parts: Vec<Value> = (0..if has_room { parts } else { 0 })
            .map(|_| {
                json!({
                    "name": "x", "text": "", "required_tags": [], "needs": self.names(keys),
                    "footprint": {"files": [], "area": ""},
                })
            })
            .collect();
        let mut payload = json!({"outcome": "finish", "follow_ups": parts});
        let mut attested = None;
        match self.dice.below(6) {
            0 => payload["outcome"] = json!("checkpoint"),
            1..=2 if has_room => {
                let names = self.names(keys);
                if let Some(name) = names.first() {
                    payload["outcome"] = json!("finish-needs-decision");
                    payload["needs_decision"] = json!(name);
                }
            }
            3..=4 if row.prs.is_empty() => {
                let (branch, sha) = (row.branch(), HEAD);
                payload["branch"] = json!({"name": branch, "head_sha": sha});
                attested = Some(attestation(&branch, sha));
            }
            _ => {}
        }
        self.input(result(at, asking(&payload, &questions), attested));
        let row = &self.sim.state.tasks[&row.task_id];
        if row.pr_intent.is_some() {
            self.input(EventBody::PrOpened(PrReadBack {
                task_id: row.task_id,
                repo: REPO.into(),
                number: row.task_id.0,
                head_sha: HEAD.into(),
            }));
        }
    }

    fn entry(&mut self, id: &DecisionId) -> Value {
        let others = self.sim.state.decisions.keys().filter(|other| *other != id);
        let others: Vec<DecisionId> = others.cloned().collect();
        let other = self.pick(&others).filter(|_| self.dice.below(6) == 0);
        if let Some(other) = other {
            return json!({"duplicate_of": other});
        }
        let grades = ["easy", "easy", "moderate", "moderate", "fundamental"];
        let options = ["A", "B"].map(|id| {
            let grade = self.pick(&grades).unwrap();
            full_option(id, grade, &[])
        });
        json!({"entry": entry_of(&options)})
    }

    /// Some run ends, well or badly.
    fn a_run_ends(&mut self) {
        let live = self.sim.state.live_attempts();
        let runs: Vec<(AttemptRef, JobId)> = live
            .map(|(job, attempt)| (at(job.job_id.0, attempt.no), job.job_id))
            .collect();
        let Some((at, job_id)) = self.pick(&runs) else {
            return;
        };
        if self.sim.attempt_state(at) == AttemptState::Assigned {
            self.sim.start(at);
        }
        let job = self.sim.state.jobs[&job_id].clone();
        let is_bad = match job.owner {
            Owner::Task { .. } => 9,
            Owner::Own { .. } => 2,
        };
        if self.dice.below(is_bad) == 0 {
            let causes = [
                Cause::InvalidResult,
                Cause::InvalidResult,
                Cause::RuntimeDropped,
            ];
            let cause = self.pick(&causes).unwrap();
            self.input(death(at, cause));
            return;
        }
        match &job.owner {
            Owner::Task { task_id, .. } => {
                let row = self.sim.state.tasks[task_id].clone();
                if row.kind == TaskKind::Fixer {
                    let sha = format!("{:040}", self.sim.state.last_seq);
                    self.input(fixer_pushed(at, &row.branch(), &sha));
                } else {
                    self.worker_ends(at, &row);
                }
            }
            Owner::Own { job, .. } => {
                if let Some(draft) = job.work.draft() {
                    let entry = self.entry(&draft.decision_id);
                    self.input(drafter_result(at, &entry));
                } else if job.work.judged_draft().is_some() {
                    let said = self
                        .pick(&["agree", "agree", "disagree", "unsure"])
                        .unwrap();
                    let rated = self.pick(&["easy", "moderate", "fundamental"]).unwrap();
                    self.input(judge_result(at, &verdict(said, rated)));
                }
            }
        }
    }

    /// A person gives a command that the core takes.
    fn a_person_acts(&mut self) {
        let ids: Vec<DecisionId> = self.sim.state.decisions.keys().cloned().collect();
        let Some(id) = self.pick(&ids) else {
            return;
        };
        let decision = &self.sim.state.decisions[&id];
        let newest = decision.newest_draft().map(|(draft_no, _)| draft_no);
        let ruled = decision
            .ruling
            .as_ref()
            .map(|ruling| ruling.option_id.clone());
        let by = self.pick(&[Person::User, Person::Driver]).unwrap();
        let option = ruled.map_or_else(|| self.pick(&["A", "B"]).unwrap().into(), |id| id.0);
        let (what, command) = match self.dice.below(6) {
            0..=1 => (
                "an answer",
                answered(&id.0, newest.unwrap_or(1), &option, by),
            ),
            2 => (
                "a mark",
                EventBody::DecisionMarkedFundamental(marked(&id.0, "x", by)),
            ),
            3 => ("a new draft", redraft(&id.0)),
            _ => {
                let withdrawn = DecisionWithdrawn {
                    decision_id: id,
                    reason: words("no longer asked"),
                    by: Person::User,
                };
                ("a withdrawal", EventBody::DecisionWithdrawn(withdrawn))
            }
        };
        if admitted(&self.sim.state, &command).is_ok() {
            self.reached.insert(what);
            self.input(command);
        }
    }

    /// GitHub shows that the checks of a pull request failed whose row followed an
    /// option, and a repair comes.
    fn a_check_fails(&mut self) {
        let state = &self.sim.state;
        let open = state.landings.iter().filter(|record| record.is_open());
        let of_a_choice = open.filter(|record| !state.tasks[&record.task_id].needs.is_empty());
        let open: Vec<(u64, String)> = of_a_choice
            .map(|record| (record.pr.number, record.head_sha.clone()))
            .collect();
        let Some((number, sha)) = self.pick(&open) else {
            return;
        };
        let mut shown = seen(number, &sha);
        shown.observed_at = self.sim.clock;
        shown.checks[0].conclusion = Some(Conclusion::Failure);
        self.input(observed(shown));
    }

    fn a_row_is_moved_by_a_person(&mut self) {
        let rows: Vec<TaskId> = self.sim.state.tasks.keys().copied().collect();
        let task_id = self.pick(&rows).unwrap();
        let reason = "x".to_owned();
        let command = if self.dice.below(3) == 0 {
            EventBody::TaskDropRequested(TaskDropRequested { task_id, reason })
        } else {
            EventBody::TaskUnstuck(TaskUnstuck {
                task_id,
                reason,
                surgery_id: None,
            })
        };
        if admitted(&self.sim.state, &command).is_ok() {
            self.input(command);
        }
    }

    fn restart(&mut self) {
        self.sim.state = fold(&self.sim.log);
        self.sim.boot(config_with_complex(None));
        self.input(host());
    }

    fn step(&mut self) {
        match self.dice.below(40) {
            0..=21 => self.a_run_ends(),
            22..=27 => self.a_person_acts(),
            28..=31 => self.a_check_fails(),
            32..=33 => self.a_row_is_moved_by_a_person(),
            34 => self.restart(),
            35 => self.stop(),
            36 => self.go_on(),
            37 if self.sim.state.tasks.len() < 24 => {
                let row = without_area(self.sim.state.next_task_id().0);
                self.input(EventBody::TaskCreated(row));
            }
            _ => {
                self.time_passes();
            }
        }
        self.check();
    }

    fn time_passes(&mut self) {
        self.sim.advance(Span::secs(20));
        self.input(heartbeat_with_room());
    }

    fn stop(&mut self) {
        let until = self.sim.clock + Span::hours(2);
        let reason = "look first".into();
        self.input(EventBody::StopSet(StopSet {
            scope: HARD,
            until,
            reason,
        }));
        self.reached.insert("a STOP");
    }

    fn go_on(&mut self) {
        self.input(EventBody::StopCleared(StopCleared { scope: HARD }));
    }

    fn check(&mut self) {
        let state = &self.sim.state;
        for decision in state.decisions.values().filter(|it| !it.is_closed()) {
            let turn = whose_turn(state, decision);
            self.reached.insert(turn.unwrap_or_else(|| {
                let id = &decision.asked.decision_id;
                panic!("{id} waits for nobody: {decision:?}")
            }));
        }
        let mut asked: BTreeMap<TaskId, usize> = BTreeMap::new();
        for row in state
            .tasks
            .values()
            .filter(|row| row.source == TaskSource::Cli)
        {
            asked.insert(row.task_id, state.questions_of_work(row).count());
        }
        let total: usize = asked.values().sum();
        assert_eq!(
            total,
            state.decisions.len(),
            "each question is of one origin"
        );
        assert!(asked.values().all(|count| *count <= 10), "{asked:?}");
        for row in state.tasks.values().filter(|row| !row.state.is_terminal()) {
            for id in unmet(state, row) {
                let decision = state.needed_decision(&id);
                assert!(
                    decision.is_some_and(|decision| !decision.is_closed()),
                    "{} waits for {id} for ever",
                    row.task_id
                );
            }
        }
    }

    /// The person answers whatever is asked, and each drafter and judge does its
    /// work. Then no question is left, and each row that waited for one goes on.
    fn answer_all(&mut self) {
        self.go_on();
        for _ in 0..200 {
            let open = self
                .sim
                .state
                .decisions
                .values()
                .filter(|it| !it.is_closed());
            let ids: Vec<DecisionId> = open.map(|it| it.asked.decision_id.clone()).collect();
            if ids.is_empty() {
                let rows = self.sim.state.tasks.values();
                let waiting = rows.filter(|row| !unmet(&self.sim.state, row).is_empty());
                assert_eq!(waiting.filter(|row| !row.state.is_terminal()).count(), 0);
                return;
            }
            for id in ids {
                self.go_on_with(&id);
            }
            self.time_passes();
            self.check();
        }
        panic!("the questions never end");
    }

    fn go_on_with(&mut self, id: &DecisionId) {
        let job = active_job_of(&self.sim.state, id).map(|job| job.job_id);
        if let Some(job_id) = job {
            let attempt = self.sim.state.jobs[&job_id].attempts.last();
            let Some(attempt) = attempt.filter(|attempt| attempt.state.is_live()) else {
                return;
            };
            let at = at(job_id.0, attempt.no);
            if attempt.state == AttemptState::Assigned {
                self.sim.start(at);
            }
            let options = ["A", "B"].map(|id| full_option(id, "fundamental", &[]));
            let entry = json!({"entry": entry_of(&options)});
            let is_judge = self.sim.state.jobs[&job_id].kind() == JobKind::Judge;
            self.input(if is_judge {
                judge_result(at, &verdict("unsure", "moderate"))
            } else {
                drafter_result(at, &entry)
            });
            return;
        }
        let decision = &self.sim.state.decisions[id];
        let ruled = decision
            .ruling
            .as_ref()
            .map(|ruling| ruling.option_id.0.clone());
        let command = match decision.newest_draft() {
            Some((draft_no, _)) => {
                let option = ruled.unwrap_or_else(|| "A".to_owned());
                answered(&id.0, draft_no, &option, Person::User)
            }
            None => redraft(&id.0),
        };
        assert_eq!(admitted(&self.sim.state, &command), Ok(()));
        self.input(command);
    }
}

/// The decisions that the row needs and that have no option in force.
fn unmet(state: &State, row: &Task) -> Vec<DecisionId> {
    let is_met = |id: &&DecisionId| {
        let decision = state.needed_decision(id);
        decision.is_some_and(|decision| decision.in_force().is_some())
    };
    row.needs.iter().filter(|id| !is_met(id)).cloned().collect()
}

fn active_job_of<'s>(state: &'s State, id: &DecisionId) -> Option<&'s state::Job> {
    state.jobs.values().find(|job| {
        let Owner::Own { job: taskless, .. } = &job.owner else {
            return false;
        };
        let work = &taskless.work;
        let subject = work.draft().or_else(|| work.judged_draft());
        job.state == JobState::Active && subject.is_some_and(|draft| draft.decision_id == *id)
    })
}

/// What an undecided question waits for: a job, or a person who can see that.
fn whose_turn(state: &State, decision: &Decision) -> Option<&'static str> {
    let id = &decision.asked.decision_id;
    if active_job_of(state, id).is_some() {
        return Some("a question waits for a job");
    }
    let of_it = Subject::Decision {
        decision_id: id.clone(),
    };
    let mut alerts = state.alerts.iter().filter(|alert| alert.subject == of_it);
    if alerts.any(|alert| {
        matches!(
            alert.kind,
            AlertKind::DecisionDraftFailed | AlertKind::DecisionJudgeFailed
        )
    }) {
        return Some("a question waits for a person who was told of a failed job");
    }
    let can_be_answered = decision
        .newest_draft()
        .is_some_and(|(draft_no, _)| draft_no == decision.drafts_ordered);
    can_be_answered.then_some("a question waits for its answer")
}

fn walks(defaults_apply: bool) -> BTreeSet<&'static str> {
    let mut reached = BTreeSet::new();
    for seed in 0..16 {
        let mut walk = Walk::new(seed, defaults_apply);
        for _ in 0..80 {
            walk.step();
        }
        assert_eq!(fold(&walk.sim.log), walk.sim.state);
        walk.answer_all();
        walk.sim.assert_no_launch_under_a_hard_stop();
        if defaults_apply == knobs::DEFAULTS_APPLY {
            walk.sim.assert_replays();
        }
        reached.append(&mut walk.reached);
    }
    reached
}

const REACHED: [&str; 13] = [
    "a STOP",
    "a duplicate",
    "a mark",
    "a name that stands for nothing",
    "a new draft",
    "a question waits for a job",
    "a question waits for a person who was told of a failed job",
    "a question waits for its answer",
    "a repair starts on an option in force",
    "a row starts on an option in force",
    "a withdrawal",
    "an answer",
    "too many questions",
];

#[test]
fn no_question_waits_for_nobody_while_every_one_waits_for_a_person() {
    assert_eq!(walks(false), BTreeSet::from(REACHED));
}

#[test]
fn no_question_waits_for_nobody_while_the_core_follows_what_is_easily_undone() {
    let mut expected = BTreeSet::from(REACHED);
    expected.insert("a default");
    assert_eq!(walks(true), expected);
}
