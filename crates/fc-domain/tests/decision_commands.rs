//! Flow 2 §8.1: who may answer, withdraw, mark or redraft a decision, in every
//! state that the events of a decision can bring it to. The texts of the refusals are in
//! `refusal_texts.rs`.

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::decision_view::{Line, Reader};
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Refused;
use fc_domain::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Folds one event in. No rule runs, so these tests say the same when a later
/// change drafts, judges or defaults a decision by itself.
fn fold_in(state: &mut State, body: EventBody) {
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
}

fn after(events: &[EventBody]) -> State {
    let mut state = State::default();
    for body in events {
        fold_in(&mut state, body.clone());
    }
    state
}

fn row(n: u64, needs: &[&str]) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        ..task(n, Priority::P2)
    })
}

fn withdrawn_by(id: &str, by: Person) -> EventBody {
    EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: id.into(),
        reason: words("no longer asked"),
        by,
    })
}

fn redraft_by(id: &str, by: Person) -> EventBody {
    EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: id.into(),
        by,
    })
}

/// The user answers while the judge of the draft still runs. What the judge
/// finds afterwards is recorded and changes neither the answer nor whose the
/// decision is (F2-J19).
#[test]
fn a_verdict_that_comes_after_the_users_answer_applies_nowhere() {
    let options = [option("A", "moderate"), option("B", "easy")];
    let mut state = after(&[raised("D-1"), drafted("D-1", 1, &options)]);
    let judge = Whose::Unrated(RatingJob::Judge { draft_no: 1 });
    assert_eq!(state.decisions[&"D-1".into()].whose(), judge);
    let by_user = answered("D-1", 1, "B", Person::User);
    assert_eq!(state.admit(&by_user), Ok(()));
    fold_in(&mut state, by_user);
    let before = state.decisions.clone();

    let verdict = judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Fundamental));
    fold_in(&mut state, verdict);
    fold_in(&mut state, defaulted("D-1", 1, "A"));

    assert_eq!(state.decisions, before);
    assert_eq!(state.judgments.len(), 1);
}

/// F2-J8 and F2-J31. Another option waits for flow 2 §7.
#[test]
fn an_answer_that_keeps_the_default_closes_the_decision_and_makes_no_task() {
    let options = [option("A", "easy"), option("B", "easy")];
    let mut sim = Sim::ready();
    for body in [
        raised("D-1"),
        drafted("D-1", 1, &options),
        defaulted("D-1", 1, "A"),
        carried("D-1", 1, "A", CarriedBy::WorkOnly),
    ] {
        fold_in(&mut sim.state, body);
    }
    let keep = answered("D-1", 1, "A", Person::Driver);
    assert_eq!(sim.state.admit(&keep), Ok(()));

    let decided = sim.input(keep.clone());

    assert_eq!(decided, []);
    let decision = &sim.state.decisions[&"D-1".into()];
    assert_eq!(decision.state, DecisionState::Answered { no_option: None });
    let ruling = decision.in_force().unwrap();
    assert_eq!((ruling.ruling_no, &*ruling.option_id.0), (1, "A"));
    assert_eq!(ruling.carried_by, Some(CarriedBy::WorkOnly));
    assert!(sim.state.admit(&keep).is_err(), "a second answer");
}

/// A row can be created later than the duplicate that it names was closed.
#[test]
fn a_task_that_needs_a_replaced_decision_keeps_the_one_that_replaced_it() {
    let mut state = after(&[
        raised("D-1"),
        raised("D-2"),
        superseded("D-1", "D-2"),
        row(1, &["D-1"]),
    ]);
    let withdraw = withdrawn_by("D-2", Person::User);
    assert!(state.admit(&withdraw).is_err());

    let ended = EventBody::TaskStateChanged(TaskStateChanged {
        task_id: TaskId(1),
        from: queued(None),
        to: TaskState::Dropped {
            reason: DropReason::PrClosed,
        },
        cause: TransitionCause::Dropped,
    });
    fold_in(&mut state, ended);

    assert_eq!(state.admit(&withdraw), Ok(()));
}

// ---------- every order of events ----------

/// What the events of one decision add up to, kept beside the core and without
/// its code.
#[derive(Default, Clone)]
struct Known {
    ordered: u32,
    /// Who ordered the last of them. Nobody ordered the first draft.
    last_order: Option<Person>,
    /// The options of each draft with their grades. The first is recommended.
    drafts: BTreeMap<u32, Vec<(&'static str, &'static str)>>,
    judged: BTreeSet<u32>,
    is_fundamental: bool,
    is_irreversible: bool,
    default: Option<&'static str>,
    is_closed: bool,
}

impl Known {
    fn newest(&self) -> Option<(u32, &[(&'static str, &'static str)])> {
        let newest = self.drafts.iter().next_back();
        newest.map(|(no, options)| (*no, options.as_slice()))
    }

    fn is_the_users(&self) -> bool {
        self.is_fundamental || self.is_irreversible
    }

    /// Whether a draft up to `last` grades the option fundamental.
    fn is_graded_fundamental(&self, option: &str, last: u32) -> bool {
        let mut graded = self.drafts.range(..=last).flat_map(|(_, options)| options);
        graded.any(|(id, grade)| *id == option && *grade == "fundamental")
    }

    fn is_the_drivers(&self) -> bool {
        let mut drafts = self.drafts.iter();
        let waits_for_judge =
            drafts.any(|(no, options)| options[0].1 == "moderate" && !self.judged.contains(no));
        !self.is_the_users() && self.drafts.contains_key(&self.ordered) && !waits_for_judge
    }

    /// Why the driver may not close it.
    fn not_the_drivers(&self) -> Option<&'static str> {
        match (self.is_the_users(), self.is_the_drivers()) {
            (true, _) => Some("the user's"),
            (false, false) => Some("not rated"),
            (false, true) => None,
        }
    }

    /// `taken`, or why the core refuses the answer.
    fn answer(&self, by: Person, draft_no: u32, option: &str) -> &'static str {
        if self.is_closed {
            return "closed";
        }
        let Some((newest, options)) = self.newest() else {
            return "no draft";
        };
        if draft_no != newest {
            return "not the newest draft";
        }
        let Some((_, grade)) = options.iter().find(|(id, _)| *id == option) else {
            return "no such option";
        };
        if self.default.is_some_and(|default| default != option) {
            return "another default";
        }
        if by == Person::User {
            return "taken";
        }
        self.not_the_drivers().unwrap_or_else(|| {
            let is_fundamental = self.is_graded_fundamental(option, u32::MAX);
            match (is_fundamental, *grade) {
                (false, _) => "taken",
                (true, "fundamental") => "fundamental now",
                (true, _) => "fundamental in an older draft",
            }
        })
    }

    /// `taken`, or why the core refuses the withdrawal.
    fn withdrawal(&self, by: Person, is_needed: bool) -> &'static str {
        if self.is_closed {
            "closed"
        } else if self.default.is_some() {
            "has a default"
        } else if is_needed {
            "needed"
        } else if by == Person::User {
            "taken"
        } else {
            self.not_the_drivers().unwrap_or("taken")
        }
    }

    /// `taken`, or why the core refuses the mark. Both people hear the same.
    fn mark(&self, is_set: bool) -> &'static str {
        match (self.is_closed, is_set) {
            (true, _) => "closed",
            (false, true) => "marked already",
            (false, false) => "taken",
        }
    }

    /// `taken`, or why the core refuses the redraft.
    fn redraft(&self, by: Person) -> &'static str {
        if self.is_closed {
            "closed"
        } else if self.default.is_some() && !self.is_the_users() {
            "has a default"
        } else if by == Person::Driver && self.newest().is_none() {
            "waits for the first draft"
        } else if by == Person::Driver
            && self.last_order == Some(Person::User)
            && !self.drafts.contains_key(&self.ordered)
        {
            "waits for the user's draft"
        } else {
            "taken"
        }
    }
}

const IDS: [&str; 3] = ["D-1", "D-2", "D-3"];
/// A draft offers some of the first three.
const OPTIONS: [&str; 4] = ["A", "B", "C", "D"];
/// Of the recommended option. A `fundamental` one makes the decision the user's
/// and ends most of what the driver can meet.
const RECOMMENDED: [&str; 8] = [
    "easy",
    "easy",
    "easy",
    "easy",
    "easy",
    "moderate",
    "moderate",
    "fundamental",
];
const OTHERS: [&str; 4] = ["easy", "easy", "moderate", "fundamental"];
const PEOPLE: [Person; 2] = [Person::User, Person::Driver];

fn pick<T: Copy>(dice: &mut Dice, from: &[T]) -> T {
    from[usize::try_from(dice.below(from.len() as u64)).unwrap()]
}

struct Walk {
    dice: Dice,
    state: State,
    known: BTreeMap<&'static str, Known>,
    /// The decision that each open task waits for, by the number of the task.
    needs: BTreeMap<u64, &'static str>,
    verdicts: u64,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut dice = Dice(seed);
        let mut events: Vec<EventBody> = IDS.map(raised).into();
        let mut needs = BTreeMap::new();
        for n in 1..=dice.below(3) {
            let id = pick(&mut dice, &IDS);
            events.push(row(n, &[id]));
            needs.insert(n, id);
        }
        let known = Known {
            ordered: 1,
            ..Known::default()
        };
        Self {
            dice,
            state: after(&events),
            known: IDS.map(|id| (id, known.clone())).into(),
            needs,
            verdicts: 0,
        }
    }

    fn fold(&mut self, body: EventBody) {
        let what = format!("{body:?}");
        fold_in(&mut self.state, body);
        for decision in self.state.decisions.values() {
            assert_each_part_has_its_date(decision, &what);
        }
    }

    /// One event of the core, a job or a person that is no answer and no
    /// withdrawal.
    fn event(&mut self) {
        let id = pick(&mut self.dice, &IDS);
        let known = self.known.get_mut(id).unwrap();
        if known.is_closed {
            return;
        }
        match self.dice.below(12) {
            0..=4 => self.draft(id),
            5 | 6 => {
                if known.default.is_none() || known.is_the_users() {
                    known.ordered += 1;
                    known.last_order = Some(Person::Driver);
                }
                self.fold(redraft(id));
            }
            7 | 8 => self.verdict(id),
            // Rarely, or every decision is soon the user's.
            9 if self.dice.below(4) == 0 => {
                let mark = marked(id, "x", pick(&mut self.dice, &PEOPLE));
                if self.dice.below(2) == 0 {
                    known.is_fundamental = true;
                    self.fold(EventBody::DecisionMarkedFundamental(mark));
                } else {
                    known.is_irreversible = true;
                    self.fold(EventBody::DecisionMarkedIrreversible(mark));
                }
            }
            10 => {
                let Some((newest, options)) = known.newest() else {
                    return;
                };
                let option = options[0].0;
                if known.is_the_drivers() && known.default.is_none() {
                    known.default = Some(option);
                }
                self.fold(defaulted(id, newest, option));
            }
            11 => self.duplicate(id),
            _ => {}
        }
    }

    /// Posts one of the drafts that are not in, in any order.
    fn draft(&mut self, id: &'static str) {
        let known = self.known.get_mut(id).unwrap();
        let missing = (1..=known.ordered).filter(|no| !known.drafts.contains_key(no));
        let missing: Vec<u32> = missing.collect();
        if missing.is_empty() {
            return;
        }
        let draft_no = pick(&mut self.dice, &missing);
        // The option in force stays in the list (flow 2 §4).
        let mut ids: BTreeSet<&str> = known.default.into_iter().collect();
        let first = pick(&mut self.dice, &OPTIONS[..3]);
        ids.extend([(); 3].map(|()| pick(&mut self.dice, &OPTIONS[..3])));
        ids.remove(first);
        let options: Vec<_> = std::iter::once(first)
            .chain(ids)
            .map(|id| {
                let is_first = id == first;
                let grades = if is_first { &RECOMMENDED[..] } else { &OTHERS };
                (id, pick(&mut self.dice, grades))
            })
            .collect();
        let has_class = self.dice.below(16) == 0;
        let written: Vec<Value> = options
            .iter()
            .enumerate()
            .map(|(at, (id, grade))| {
                if has_class && at + 1 == options.len() {
                    option_of_class(id, grade, "paid")
                } else {
                    option(id, grade)
                }
            })
            .collect();
        known.drafts.insert(draft_no, options);
        let sets_the_direction = known
            .drafts
            .iter()
            .any(|(no, options)| known.is_graded_fundamental(options[0].0, *no));
        known.is_irreversible |= has_class;
        known.is_fundamental |= sets_the_direction;
        self.fold(drafted(id, draft_no, &written));
    }

    fn verdict(&mut self, id: &'static str) {
        let known = self.known.get_mut(id).unwrap();
        let draft_no = 1 + u32::try_from(self.dice.below(u64::from(known.ordered))).unwrap();
        if !known.drafts.contains_key(&draft_no) {
            return;
        }
        let rated = [
            None,
            Some(Rating::Easy),
            Some(Rating::Easy),
            Some(Rating::Moderate),
            Some(Rating::Moderate),
            Some(Rating::Moderate),
            Some(Rating::Moderate),
            Some(Rating::Fundamental),
            Some(Rating::Irreversible),
        ];
        let rated = pick(&mut self.dice, &rated);
        known.judged.insert(draft_no);
        known.is_fundamental |= rated == Some(Rating::Fundamental);
        known.is_irreversible |= rated == Some(Rating::Irreversible);
        self.verdicts += 1;
        self.fold(judged(self.verdicts, id, draft_no, Agreement::Agree, rated));
    }

    /// `id` closes as a duplicate of another decision that is not closed.
    fn duplicate(&mut self, id: &'static str) {
        let by = pick(&mut self.dice, &IDS);
        if by == id || self.known[by].is_closed || self.dice.below(4) > 0 {
            return;
        }
        let closed = self.known.get_mut(id).unwrap();
        closed.is_closed = true;
        let (is_fundamental, is_irreversible) = (closed.is_fundamental, closed.is_irreversible);
        let heir = self.known.get_mut(by).unwrap();
        heir.is_fundamental |= is_fundamental;
        heir.is_irreversible |= is_irreversible;
        for need in self.needs.values_mut().filter(|need| **need == id) {
            *need = by;
        }
        self.fold(superseded(id, by));
    }

    /// A command as a person can type it: the newest draft or another, an option
    /// that is there or not. Folds it in when the core takes it.
    fn command(&mut self, tally: &mut BTreeMap<(&'static str, &'static str, &'static str), u32>) {
        let id = pick(&mut self.dice, &IDS);
        let by = pick(&mut self.dice, &PEOPLE);
        let known = &self.known[id];
        let is_needed = self.needs.values().any(|need| *need == id);
        let (name, command, expected) = match self.dice.below(8) {
            0 | 1 => {
                let expected = known.withdrawal(by, is_needed);
                ("withdraw", withdrawn_by(id, by), expected)
            }
            2 => {
                let mark = EventBody::DecisionMarkedFundamental(marked(id, "y", by));
                let expected = known.mark(known.is_fundamental);
                ("mark-fundamental", mark, expected)
            }
            3 => {
                let mark = EventBody::DecisionMarkedIrreversible(marked(id, "y", by));
                let expected = known.mark(known.is_irreversible);
                ("mark-irreversible", mark, expected)
            }
            4 => ("redraft", redraft_by(id, by), known.redraft(by)),
            _ => {
                let newest = known.newest().map_or(1, |(no, _)| no);
                let draft_no = pick(&mut self.dice, &[newest, newest, newest, 1, newest + 1]);
                let option = pick(&mut self.dice, &OPTIONS);
                let expected = known.answer(by, draft_no, option);
                ("answer", answered(id, draft_no, option, by), expected)
            }
        };

        // A page is slow to write, and a walk is in the same state for many commands.
        if self.state.last_seq.is_multiple_of(6) {
            self.assert_the_page_has_every_answer(id, by);
        }
        let verdict = self.state.admit(&command);

        let is_taken = expected == "taken";
        assert_eq!(
            verdict.is_ok(),
            is_taken,
            "{command:?}: {expected}, {verdict:?}"
        );
        *tally.entry((by.name(), name, expected)).or_default() += 1;
        match verdict {
            Err(Refused(why)) => {
                self.assert_its_commands_work(&why, by);
                if why.contains("To withdraw it, end each") {
                    assert_eq!(self.known[id].withdrawal(by, false), "taken", "{why}");
                }
            }
            // Not each time, or every walk is short.
            Ok(()) if self.dice.below(12) == 0 => {
                let known = self.known.get_mut(id).unwrap();
                match name {
                    "mark-fundamental" => known.is_fundamental = true,
                    "mark-irreversible" => known.is_irreversible = true,
                    "redraft" => {
                        known.ordered += 1;
                        known.last_order = Some(by);
                    }
                    _ => known.is_closed = true,
                }
                self.fold(command);
                let id = DecisionId::from(id);
                let standing = self.state.standing(&id, by);
                self.assert_its_commands_work(&standing, by);
            }
            Ok(()) => {}
        }
    }

    /// The page of a decision has one command for each option that the reader can
    /// choose now, and names those that only the user can choose.
    fn assert_the_page_has_every_answer(&self, id: &str, by: Person) {
        let reader = Reader {
            person: by,
            defaults_apply: true,
            time: |_| String::new(),
        };
        let page = decision_shown(&self.state, id, reader);
        let mut printed = BTreeMap::new();
        let mut who = by;
        for line in page {
            match line {
                Line::Core(line) if line.contains("nly the user can ") => who = Person::User,
                Line::Command(command) => {
                    let command = command.strip_prefix("    core decision answer ");
                    printed.insert(command.unwrap().to_owned(), who);
                }
                Line::Core(_) | Line::Terminal(_) | Line::Quote(_) => {}
            }
        }
        let known = &self.known[id];
        let mut expected = BTreeMap::new();
        let newest = known.newest().into_iter();
        for (no, (option, _)) in newest.flat_map(|(no, all)| all.iter().map(move |o| (no, o))) {
            let who = [by, Person::User]
                .into_iter()
                .find(|who| known.answer(*who, no, option) == "taken");
            let command = format!("{id} --draft {no} --option {option}");
            expected.extend(who.map(|who| (command, who)));
        }
        assert_eq!(printed, expected);
    }

    /// Runs what a refusal tells the person to run, with the token that it names.
    fn assert_its_commands_work(&self, why: &str, by: Person) {
        if let Some((_, other)) = why.split_once("Give the command for ") {
            assert!(!self.known[other].is_closed, "{why}");
        }
        let pieces: Vec<&str> = why.split('`').collect();
        for (at, command) in pieces.iter().enumerate().skip(1).step_by(2) {
            let by = if pieces[at - 1].ends_with("ask the user to run ") {
                Person::User
            } else {
                by
            };
            let parts: Vec<&str> = command.split(' ').collect();
            let command = match parts.as_slice() {
                [
                    "core",
                    "decision",
                    "answer",
                    id,
                    "--draft",
                    no,
                    "--option",
                    option,
                ] => {
                    let draft_no = no.parse().unwrap();
                    let recommended = self.known[id].drafts[&draft_no][0].0;
                    let option = option.replace("<option>", recommended);
                    answered(id, draft_no, &option, by)
                }
                ["core", "decision", "withdraw", id, "--reason", "<why>"] => withdrawn_by(id, by),
                ["core", "decision", "redraft", id] => redraft_by(id, by),
                [
                    "core",
                    "decision",
                    "mark-fundamental",
                    id,
                    "--reason",
                    "<why>",
                ] => EventBody::DecisionMarkedFundamental(marked(id, "y", by)),
                ["core", "task", "drop", id, "--reason", "<why>"] => {
                    EventBody::TaskDropRequested(TaskDropRequested {
                        task_id: id.parse().unwrap(),
                        reason: "x".into(),
                    })
                }
                ["core", "task", "add"] => continue,
                other => panic!("{other:?} is no command"),
            };
            assert_eq!(self.state.admit(&command), Ok(()), "{why}");
        }
    }
}

/// F2-J115. A page of what happened leaves out what has no date.
fn assert_each_part_has_its_date(decision: &Decision, after: &str) {
    let dates = &decision.dates;
    let parts = [
        (
            "fundamental",
            decision.fundamental.is_some(),
            dates.fundamental,
        ),
        (
            "irreversible",
            decision.irreversible.is_some(),
            dates.irreversible,
        ),
        ("the end", decision.is_closed(), dates.closed),
    ];
    for (part, is_set, date) in parts {
        assert_eq!(is_set, date.is_some(), "{part} after {after}");
    }
    let is_default = decision.state == DecisionState::Defaulted;
    assert!(!is_default || dates.defaulted.is_some(), "{after}");
    let ordered: Vec<_> = decision.ordered_by.keys().collect();
    assert_eq!(ordered, dates.ordered.keys().collect::<Vec<_>>(), "{after}");
    for draft in decision.drafts.values() {
        assert_eq!(
            draft.verdict.is_some(),
            draft.judged_at.is_some(),
            "{after}"
        );
    }
}

/// Flow 2 refusals 4, 5, 10 and 18, and the safeguard of the user: whatever
/// came before, the driver settles only what is the driver's own.
#[test]
fn whatever_the_order_of_events_the_driver_settles_only_the_drivers_own_decision() {
    let mut tally = BTreeMap::new();
    for seed in 0..4_000 {
        let mut walk = Walk::new(seed);
        for _ in 0..60 {
            walk.event();
            walk.command(&mut tally);
        }
        for (id, known) in &walk.known {
            let decision = &walk.state.decisions[&DecisionId::from(*id)];
            assert_eq!(decision.is_closed(), known.is_closed);
            assert_eq!(decision.drafts_ordered, known.ordered);
            let marks = [&decision.fundamental, &decision.irreversible].map(Option::is_some);
            let expected = [known.is_fundamental, known.is_irreversible];
            assert_eq!(marks, expected, "{id} of walk {seed}");
            if known.is_the_users() {
                assert_eq!(decision.whose(), Whose::User, "{id} of walk {seed}");
                assert_ne!(decision.state, DecisionState::Defaulted);
            }
        }
    }
    // The driver meets every reason, and the user those that hold for everybody.
    let for_all = [
        ("answer", "taken"),
        ("answer", "closed"),
        ("answer", "no draft"),
        ("answer", "not the newest draft"),
        ("answer", "no such option"),
        ("answer", "another default"),
        ("withdraw", "taken"),
        ("withdraw", "closed"),
        ("withdraw", "has a default"),
        ("withdraw", "needed"),
        ("mark-fundamental", "taken"),
        ("mark-fundamental", "closed"),
        ("mark-fundamental", "marked already"),
        ("mark-irreversible", "taken"),
        ("mark-irreversible", "closed"),
        ("mark-irreversible", "marked already"),
        ("redraft", "taken"),
        ("redraft", "closed"),
        ("redraft", "has a default"),
    ];
    let for_the_driver = [
        ("answer", "the user's"),
        ("answer", "not rated"),
        ("redraft", "waits for the first draft"),
        ("redraft", "waits for the user's draft"),
        ("answer", "fundamental now"),
        ("answer", "fundamental in an older draft"),
        ("withdraw", "the user's"),
        ("withdraw", "not rated"),
    ];
    let user = for_all.map(|(name, why)| ("user", name, why));
    let driver = [&for_all[..], &for_the_driver].concat();
    let driver = driver.iter().map(|(name, why)| ("driver", *name, *why));
    let expected: BTreeSet<_> = driver.chain(user).collect();
    assert_eq!(tally.keys().copied().collect::<BTreeSet<_>>(), expected);
    assert!(tally.values().all(|times| *times >= 15), "{tally:?}");
}
