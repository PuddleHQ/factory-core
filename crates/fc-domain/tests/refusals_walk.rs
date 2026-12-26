//! Flow 2 §11, refusals 1, 2, 4 and 18, and a hard STOP, while the user and the driver
//! give the commands of `reached` in any order, and drafters, judges and tasks run, die
//! and end. The second model reads the log and says what may happen. No decision of the
//! walks is that of a redesign.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::gate_model::{Seen, decision_of};
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::{AttemptState, Owner};
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const IDS: [&str; 3] = ["D-1", "D-2", "D-3"];
const ONLY_THE_USERS: &str = "the driver chooses a fundamental option of its own decision";

/// One that has room for everything.
fn host() -> EventBody {
    let mut host = registration("h1", 40_000, &[]);
    host.resources.ram_mb = 100_000_000;
    host.resources.disk_gb_free = 1_000_000;
    host.resources.disk_gb_total = 1_000_000;
    host.runtimes = vec![runtime(true, 1_000)];
    EventBody::HostRegistered(host)
}

fn dropped(n: u64) -> EventBody {
    EventBody::TaskDropRequested(TaskDropRequested {
        task_id: TaskId(n),
        reason: "not needed".into(),
    })
}

/// What the log says of a decision beside what a default needs.
#[derive(Default)]
struct Of {
    seen: Seen,
    /// The option of the ruling, which no other one can replace yet.
    ruled: Option<String>,
    is_closed: bool,
}

impl Of {
    fn takes_answer(&self, option: &str, by: Person) -> bool {
        self.is_open_for(option)
            && (by == Person::User || (self.seen.is_the_drivers() && !self.is_fundamental(option)))
    }

    /// Whether the user can choose it now.
    fn is_open_for(&self, option: &str) -> bool {
        let is_another = self.ruled.as_ref().is_some_and(|ruled| ruled != option);
        !self.is_closed && !self.seen.entries.is_empty() && !is_another
    }

    /// Whether the driver may settle the decision, and yet not with this option.
    fn is_only_the_users(&self, option: &str) -> bool {
        self.is_open_for(option) && self.seen.is_the_drivers() && self.is_fundamental(option)
    }

    /// Whether some draft gave the option this grade.
    fn is_fundamental(&self, option: &str) -> bool {
        let entries = self.seen.entries.values();
        let mut options = entries.flat_map(|entry| entry["options"].as_array().unwrap());
        options.any(|given| given["id"] == option && given["reversibility"] == "fundamental")
    }
}

struct Walk {
    sim: Sim,
    dice: Dice,
    of: BTreeMap<String, Of>,
    is_stopped: bool,
    /// Which commands were taken and refused, and what else came to pass.
    reached: BTreeSet<String>,
}

impl Walk {
    fn new(seed: u64, defaults_apply: bool) -> Self {
        let mut config = config_with_complex(None);
        let frontier = config.tiers[&Tier::Complex].clone();
        config.tiers.insert(Tier::Frontier, frontier);
        let mut sim = Sim::ready_with(config);
        sim.defaults_apply = defaults_apply;
        let mut walk = Self {
            sim,
            dice: Dice(seed),
            of: IDS.map(|id| (id.to_owned(), Of::default())).into(),
            is_stopped: false,
            reached: BTreeSet::new(),
        };
        walk.input(host());
        // Each of three tasks asks a question, and one more waits for its answer.
        for n in [1, 3, 5] {
            walk.input(EventBody::TaskCreated(without_area(n)));
            let at = walk.sim.current(n);
            walk.sim.start(at);
            let asks = json!({"outcome": "finish-needs-decision", "needs_decision": "q1"});
            walk.input(result(at, worker_payload(&asks), None));
        }
        assert_eq!(walk.sim.state.decisions.len(), IDS.len());
        // Nothing waits for D-3, so a person can withdraw it.
        walk.gives(Person::User, dropped(6));
        walk
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        let below = u64::try_from(from.len()).unwrap();
        from[usize::try_from(self.dice.below(below)).unwrap()].clone()
    }

    /// Records an input, and holds each event of the pass to the model.
    fn input(&mut self, body: EventBody) {
        let decisions = self.sim.input(body.clone());
        for body in [body].iter().chain(&decisions) {
            self.is_stopped |= matches!(body, EventBody::StopSet(_));
            self.is_stopped &= !matches!(body, EventBody::StopCleared(_));
            if let EventBody::AttemptCreated(run) = body {
                assert!(!self.is_stopped, "{run:?} launches under a hard STOP");
                self.reached.insert("a launch".into());
            }
            if let EventBody::JudgmentRecorded(judgment) = body
                && let Judged::DecisionDefault { subject, .. } = &judgment.judged
            {
                let of_it = self.of.get_mut(&subject.decision_id.0).unwrap();
                of_it.seen.judge(judgment);
            }
            if let Some(id) = decision_of(body) {
                self.sees(&id, body);
            }
        }
        for (id, of_it) in &self.of {
            let Some(decision) = self.sim.state.decisions.get(&id.as_str().into()) else {
                continue;
            };
            let is_marked = decision.fundamental.is_some() || decision.irreversible.is_some();
            let is_defaulted = decision.state == DecisionState::Defaulted;
            assert!(!(is_marked && is_defaulted), "{id}: refusal 18");
            assert!(
                !is_defaulted || of_it.seen.is_the_drivers(),
                "{id}: refusal 18"
            );
        }
    }

    /// One event of a decision.
    fn sees(&mut self, id: &str, body: &EventBody) {
        let of_it = self.of.get_mut(id).unwrap();
        if let EventBody::DecisionDefaulted(default) = body {
            assert!(self.sim.defaults_apply, "the switch holds every default");
            let option = default.option_id.0.clone();
            let applied = (default.draft_no, option.clone(), default.judgment_id);
            let allowed = of_it.seen.allowed();
            assert_eq!(allowed, Some(applied), "{id}: refusals 1 and 2");
            of_it.ruled = Some(option);
            self.reached.insert("a default".into());
        }
        of_it.is_closed |= matches!(
            body,
            EventBody::DecisionAnswered(_)
                | EventBody::DecisionWithdrawn(_)
                | EventBody::DecisionClosed(_)
        );
        of_it.seen.see(body);
    }

    /// Gives a command if the core takes it. Returns whether it does.
    fn gives(&mut self, by: Person, body: EventBody) -> bool {
        let is_taken = admitted(&self.sim.state, &body).is_ok();
        let how = if is_taken { "taken" } else { "refused" };
        self.reached
            .insert(format!("{by:?} {} {how}", body.type_name()));
        if is_taken {
            self.input(body);
        }
        is_taken
    }

    fn a_command(&mut self) {
        let id = self.pick(&IDS);
        let by = self.pick(&[Person::User, Person::Driver]);
        let decision_id = DecisionId::from(id);
        let rows = self.sim.state.tasks.values();
        let open: Vec<TaskId> = rows
            .filter(|row| !row.state.is_terminal())
            .map(|row| row.task_id)
            .collect();
        let task_id = if open.is_empty() {
            TaskId(1)
        } else {
            self.pick(&open)
        };
        let command = match self.dice.below(18) {
            0..=3 => return self.an_answer(id, by),
            4 | 5 => EventBody::DecisionWithdrawn(DecisionWithdrawn {
                decision_id,
                reason: words("no longer asked"),
                by,
            }),
            6 => EventBody::DecisionMarkedFundamental(marked(id, "x", by)),
            7 => EventBody::DecisionMarkedIrreversible(marked(id, "x", by)),
            8 | 9 => EventBody::DecisionRedraftRequested(DecisionRedraft { decision_id, by }),
            10 | 11 => EventBody::DecisionSteered(DecisionSteered {
                decision_id,
                proposal: words("why not?"),
                by,
            }),
            12 | 13 => EventBody::DecisionDeferred(DecisionDeferred {
                decision_id,
                until: task_id,
                by,
            }),
            14 | 15 => dropped(task_id.0),
            _ => unstick(task_id.0, "try again"),
        };
        let is_the_drivers = self.of[id].seen.is_the_drivers();
        let is_withdrawn = matches!(command, EventBody::DecisionWithdrawn(_));
        let is_taken = self.gives(by, command);
        let may_be = by == Person::User || is_the_drivers;
        assert!(!is_withdrawn || !is_taken || may_be, "{id}: refusal 10");
    }

    fn an_answer(&mut self, id: &str, by: Person) {
        let mut answer = (id, self.pick(&["A", "B"]), by);
        // By chance one walk in 40 comes to this.
        let options = IDS.iter().flat_map(|id| [(*id, "A"), (*id, "B")]);
        let mut only_the_users =
            options.filter(|(id, option)| self.of[*id].is_only_the_users(option));
        if let Some((id, option)) = only_the_users.next()
            && self.dice.below(2) == 0
        {
            answer = (id, option, Person::Driver);
        }
        let (id, option, by) = answer;
        let of_it = &self.of[id];
        if by == Person::Driver && of_it.is_only_the_users(option) {
            self.reached.insert(ONLY_THE_USERS.into());
        }
        let newest = of_it.seen.entries.keys().next_back().copied().unwrap_or(1);
        let expected = of_it.takes_answer(option, by);
        let command = answered(id, newest, option, by);
        assert_eq!(
            self.gives(by, command),
            expected,
            "{id} {option} {by:?}: refusal 4"
        );
    }

    /// Some run starts, dies or brings its result.
    fn a_run_goes_on(&mut self) {
        let live = self.sim.state.live_attempts();
        let runs: Vec<AttemptRef> = live
            .map(|(job, attempt)| at(job.job_id.0, attempt.no))
            .collect();
        if runs.is_empty() {
            return;
        }
        let at = self.pick(&runs);
        if self.sim.attempt_state(at) == AttemptState::Assigned {
            self.sim.start(at);
        }
        let job = self.sim.state.jobs[&at.job_id].clone();
        let Owner::Own { job: taskless, .. } = &job.owner else {
            return self.a_task_ends(at, job.kind());
        };
        if self.dice.below(10) == 0 {
            self.input(death(at, Cause::InvalidResult));
        } else if taskless.work.judged_draft().is_some() {
            let said = self.pick(&["agree", "agree", "agree", "disagree", "unsure"]);
            let ratings = [
                "easy",
                "moderate",
                "moderate",
                "moderate",
                "fundamental",
                "irreversible",
            ];
            let rated = self.pick(&ratings);
            let mut word = verdict(said, rated);
            if self.dice.below(8) == 0 {
                word["irreversible_options"] = json!(["B"]);
            }
            self.input(judge_result(at, &word));
        } else {
            let entry = self.entry();
            self.input(drafter_result(at, &entry));
        }
    }

    fn a_task_ends(&mut self, at: AttemptRef, kind: JobKind) {
        let is_research = kind == JobKind::Research;
        let input = if self.dice.below(3) != 0 {
            death(at, Cause::InvalidResult)
        } else if is_research {
            let findings = json!({"schema": "research/1", "kind": "research",
                "payload": {"findings": "It can be done."}, "brief_final": brief_final()});
            result(at, findings, None)
        } else {
            result(at, worker_payload(&json!({"outcome": "finish"})), None)
        };
        self.input(input);
    }

    fn entry(&mut self) -> Value {
        let options = ["A", "B"].map(|id| {
            let grade = self.pick(&["easy", "moderate", "moderate", "moderate", "fundamental"]);
            let mut option = full_option(id, grade, &[]);
            if self.dice.below(20) == 0 {
                option["irreversible_class"] = json!("outward");
            }
            option
        });
        json!({"entry": entry_of(&options)})
    }

    fn step(&mut self) {
        match self.dice.below(20) {
            0..=8 => self.a_run_goes_on(),
            9..=17 => self.a_command(),
            18 => {
                let until = self.sim.clock + Span::hours(1);
                let scope = StopScope::Hard;
                let reason = "look first".into();
                let stop = StopSet {
                    scope,
                    until,
                    reason,
                };
                self.gives(Person::User, EventBody::StopSet(stop));
            }
            _ => {
                let scope = StopScope::Hard;
                let clear = EventBody::StopCleared(StopCleared { scope });
                self.gives(Person::User, clear);
            }
        }
    }
}

/// Holds each step of the walks to the model. Returns what came to pass.
fn walks(seeds: Range<u64>, defaults_apply: bool) -> BTreeSet<String> {
    let mut reached = BTreeSet::new();
    for seed in seeds {
        let mut walk = Walk::new(seed, defaults_apply);
        for _ in 0..80 {
            walk.step();
        }
        if defaults_apply == knobs::DEFAULTS_APPLY {
            walk.sim.assert_replays();
        }
        reached.append(&mut walk.reached);
    }
    reached
}

/// Each command is taken from both people and refused to both.
fn reached() -> BTreeSet<String> {
    let commands = [
        "decision.answered",
        "decision.deferred",
        "decision.marked_fundamental",
        "decision.marked_irreversible",
        "decision.redraft_requested",
        "decision.steered",
        "decision.withdrawn",
        "task.drop_requested",
        "task.unstuck",
    ];
    let ways = commands.into_iter().flat_map(|name| {
        ["User", "Driver"]
            .into_iter()
            .flat_map(move |by| ["taken", "refused"].map(|how| format!("{by} {name} {how}")))
    });
    let stop = ["set taken", "cleared taken", "cleared refused"];
    let stop = stop.map(|how| format!("User stop.{how}"));
    let others = ["a launch", ONLY_THE_USERS].map(str::to_owned);
    ways.chain(stop).chain(others).collect()
}

#[test]
fn no_command_leads_to_a_refused_step_while_every_decision_waits_for_a_person() {
    assert_eq!(walks(91_000..91_040, false), reached());
}

#[test]
fn no_command_leads_to_a_refused_step_while_defaults_apply() {
    let mut expected = reached();
    expected.insert("a default".into());
    assert_eq!(walks(91_240..91_280, true), expected);
}
