//! Flow 2 §4 and §8: `core decision redraft` with drafts that the drafters bring.
//! Each command goes through `State::admit`, as the writer gives it.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::Owner;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PEOPLE: [Person; 2] = [Person::User, Person::Driver];

fn asked() -> Sim {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(raised("D-1"));
    sim
}

fn decision(sim: &Sim) -> &Decision {
    &sim.state.decisions[&"D-1".into()]
}

fn redraft_by(by: Person) -> EventBody {
    EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: "D-1".into(),
        by,
    })
}

fn fundamental_by(by: Person) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked("D-1", "it sets the direction", by))
}

/// Gives a command that the core has to take.
fn give(sim: &mut Sim, command: EventBody) -> Vec<EventBody> {
    assert_eq!(sim.state.admit(&command), Ok(()));
    sim.input(command)
}

/// The result of a drafter that offers these options, all of them easy. So the first
/// one applies by itself when the decision is the driver's.
fn offers(ids: &[&str]) -> Value {
    let options: Vec<Value> = ids.iter().map(|id| full_option(id, "easy", &[])).collect();
    json!({"entry": entry_of(&options)})
}

/// The same with a moderate first option, which waits for the word of a judge.
fn offers_moderate(ids: &[&str]) -> Value {
    with(
        offers(ids),
        "/entry/options/0/reversibility",
        json!("moderate"),
    )
}

/// Draft `draft_no` of these options, and a judge that does not agree with it: so the
/// decision is open, and the driver's unless it is marked.
fn draft_left_open(sim: &mut Sim, draft_no: u32, ids: &[&str]) {
    draft(sim, "D-1", draft_no, &offers_moderate(ids));
    if decision(sim).whose() != Whose::User {
        judge_draft(sim, "D-1", draft_no, &verdict("disagree", "moderate"));
    }
    assert_eq!(decision(sim).state, DecisionState::Open);
}

fn offered(sim: &Sim) -> Vec<&str> {
    let (_, entry) = decision(sim).newest_draft().expect("a draft");
    let ids = entry.options.iter().map(|option| option.id.0.as_str());
    ids.collect()
}

/// D-1 with a draft of A and B, which waits for the driver.
fn drafted_once() -> Sim {
    let mut sim = asked();
    draft_left_open(&mut sim, 1, &["A", "B"]);
    sim
}

/// D-1 with a draft of A and B, of which A applies by default.
fn defaulted_once() -> Sim {
    let mut sim = asked();
    draft(&mut sim, "D-1", 1, &offers(&["A", "B"]));
    assert_eq!(decision(&sim).state, DecisionState::Defaulted);
    sim
}

type Order = fn(&mut Sim, Person);

/// F2-J86. The driver cannot take away an option that the user may want.
#[test]
fn a_draft_that_the_driver_ordered_keeps_every_option_of_the_users_decision() {
    // The mark can come before the order, while the draft is written, or never.
    let before = |sim: &mut Sim, by| {
        give(sim, fundamental_by(Person::Driver));
        give(sim, redraft_by(by));
    };
    let after = |sim: &mut Sim, by| {
        give(sim, redraft_by(by));
        give(sim, fundamental_by(Person::Driver));
    };
    let never = |sim: &mut Sim, by| {
        give(sim, redraft_by(by));
    };
    let missing = "there is no option \"A\", which a new draft has to keep under this `id`; there \
                   is no option \"B\", which a new draft has to keep under this `id`";
    let cases: [(Order, Person, Option<&str>); 5] = [
        (before, Person::Driver, Some(missing)),
        (after, Person::Driver, Some(missing)),
        (never, Person::Driver, None),
        (before, Person::User, None),
        (after, Person::User, None),
    ];
    for (order, by, refusal) in cases {
        let mut sim = drafted_once();
        order(&mut sim, by);

        let decisions = draft(&mut sim, "D-1", 2, &offers(&["C", "D"]));

        assert_eq!(refused(&decisions), refusal);
        if refusal.is_some() {
            draft(&mut sim, "D-1", 2, &offers(&["C", "B", "A"]));
            assert_eq!(offered(&sim), ["C", "B", "A"]);
        } else {
            assert_eq!(offered(&sim), ["C", "D"]);
        }
    }
}

/// F2-J86. Two orders in a row do not drop an option either: the first draft that
/// is late has to keep them too, or the second would only keep what that one has.
#[test]
fn a_late_draft_that_the_driver_ordered_keeps_every_option_too() {
    let mut sim = drafted_once();
    give(&mut sim, fundamental_by(Person::User));
    give(&mut sim, redraft_by(Person::Driver));
    let late = start_drafter(&mut sim, "D-1", 2);
    give(&mut sim, redraft_by(Person::Driver));

    let decisions = sim.input(drafter_result(late, &offers(&["C", "D"])));

    assert!(refused(&decisions).is_some());
    assert_eq!(offered(&sim), ["A", "B"]);
    let kept = decision(&sim).options_to_keep(3);
    assert_eq!(kept, [&"A".into(), &"B".into()].into());

    // What the user dropped stays dropped.
    give(&mut sim, redraft_by(Person::User));
    draft(&mut sim, "D-1", 4, &offers(&["C", "D"]));
    give(&mut sim, redraft_by(Person::Driver));
    draft(&mut sim, "D-1", 5, &offers(&["C", "D", "E"]));
    assert_eq!(offered(&sim), ["C", "D", "E"]);
}

/// A kept option has to have its id again and not its texts. So a draft at the limit
/// leaves room for the next one: the same entry, or a shorter one, is taken.
#[test]
fn a_draft_that_keeps_the_options_of_one_at_the_limit_fits() {
    let long = with(offers(&["A", "B"]), "/entry/detail_md", json!(""));
    let room = knobs::DECISION_ENTRY_MAX - long["entry"].to_string().len();
    let at_the_limit = with(long, "/entry/options/1/summary", json!("x".repeat(room)));
    let room = knobs::DECISION_ENTRY_MAX - at_the_limit["entry"].to_string().len();
    let at_the_limit = with(at_the_limit, "/entry/detail_md", json!("x".repeat(room)));
    let mut sim = asked();
    draft(&mut sim, "D-1", 1, &at_the_limit);
    give(&mut sim, fundamental_by(Person::Driver));

    for draft_no in 2..=3 {
        give(&mut sim, redraft_by(Person::Driver));
        let decisions = draft(&mut sim, "D-1", draft_no, &at_the_limit);
        assert_eq!(refused(&decisions), None);
    }

    give(&mut sim, redraft_by(Person::Driver));
    draft(&mut sim, "D-1", 4, &offers(&["A", "B", "C"]));
    assert_eq!(offered(&sim), ["A", "B", "C"]);
}

/// F2-J87. Each order cancels the drafter before it.
#[test]
fn the_driver_cannot_keep_the_first_draft_away() {
    let refusal = |draft_no: u32, whose: &str| {
        Err(state::Refused(format!(
            "D-1 has no draft yet, and the drafter of draft {draft_no} has not finished, so the \
             driver cannot order another one. {whose}. Wait for the draft, or ask the user to run \
             `core decision redraft D-1` with the user's own token"
        )))
    };
    let unrated = |draft_no: u32| {
        format!(
            "D-1 is not rated yet: the drafter of draft {draft_no} has not finished, and what it \
             finds can still make this the user's decision"
        )
    };
    let driver = redraft_by(Person::Driver);
    let mut sim = asked();
    let job = sim.state.jobs.keys().last().expect("the drafter").0;
    // It is placed, runs, and waits to run again.
    assert_eq!(sim.state.admit(&driver), refusal(1, &unrated(1)));
    sim.start(at(job, 1));
    assert_eq!(sim.state.admit(&driver), refusal(1, &unrated(1)));
    sim.input(death(at(job, 1), Cause::InvalidResult));
    assert_eq!(sim.state.admit(&driver), refusal(1, &unrated(1)));
    give(&mut sim, fundamental_by(Person::Driver));
    let direction = "D-1 is the user's decision, because it sets the direction (fundamental)";
    assert_eq!(sim.state.admit(&driver), refusal(1, direction));

    // The draft that the user orders instead is a first draft too.
    give(&mut sim, redraft_by(Person::User));
    assert_eq!(sim.state.admit(&driver), refusal(2, direction));

    for _ in 0..3 {
        let decisions = draft(&mut sim, "D-1", 2, &json!({}));
        assert!(refused(&decisions).is_some());
    }
    give(&mut sim, driver.clone());
    assert_eq!(sim.state.admit(&driver), refusal(3, direction));

    draft(&mut sim, "D-1", 3, &offers(&["A", "B"]));
    give(&mut sim, driver.clone());
    // The user can answer draft 3 meanwhile, so no order keeps anything away.
    give(&mut sim, driver);
    give(&mut sim, answered("D-1", 3, "A", Person::User));
}

/// F2-J87. What the user ordered comes, whatever the driver orders.
#[test]
fn the_driver_cannot_cancel_a_draft_that_the_user_ordered() {
    let driver = redraft_by(Person::Driver);
    let refusal = |whose: &str| {
        Err(state::Refused(format!(
            "the user ordered draft 2 of D-1, and the drafter of draft 2 has not finished, so the \
             driver cannot order another one. {whose}. Wait for the draft, or ask the user to run \
             `core decision redraft D-1` with the user's own token"
        )))
    };
    let unrated = "D-1 is not rated yet: the drafter of draft 2 has not finished, and what it finds \
                   can still make this the user's decision";
    let mut sim = drafted_once();
    give(&mut sim, redraft_by(Person::User));
    assert_eq!(sim.state.admit(&driver), refusal(unrated));
    give(&mut sim, fundamental_by(Person::Driver));
    let direction = "D-1 is the user's decision, because it sets the direction (fundamental)";
    assert_eq!(sim.state.admit(&driver), refusal(direction));

    let mut failed = drafted_once();
    give(&mut failed, redraft_by(Person::User));
    for _ in 0..3 {
        assert_eq!(failed.state.admit(&driver), refusal(unrated));
        let decisions = draft(&mut failed, "D-1", 2, &json!({}));
        assert!(refused(&decisions).is_some());
    }
    give(&mut failed, driver.clone());
    // Draft 3 is the driver's own.
    give(&mut failed, driver.clone());

    draft(&mut sim, "D-1", 2, &offers(&["A", "B"]));
    give(&mut sim, driver);
}

/// F2-J88. The tasks of a ruling come from its own draft, so an answer that names a
/// later draft must not read another option there.
#[test]
fn a_new_draft_keeps_the_option_of_a_ruling_as_it_is_carried_out() {
    let with_dep = row_of("r1", &["T-5"]);
    let first = [
        full_option("A", "easy", std::slice::from_ref(&with_dep)),
        full_option("B", "easy", &[]),
    ];
    let first = json!({"entry": entry_of(&first)});
    let ordered = || {
        let mut sim = asked();
        sim.input(EventBody::TaskCreated(task(5, Priority::P2)));
        draft(&mut sim, "D-1", 1, &first);
        give(&mut sim, fundamental_by(Person::Driver));
        give(&mut sim, redraft_by(Person::User));
        // A new row could not name it any more.
        let dep = sim.state.tasks.get_mut(&TaskId(5)).expect("T-5");
        dep.state = TaskState::Dropped {
            reason: DropReason::User,
        };
        sim
    };
    let refusal = |changed: &str| {
        format!(
            "option A: the core carries this option out as draft 1 has it, so these have to stay \
             as they are there: {changed}"
        )
    };
    let title = with(first.clone(), "/entry/options/0/title", json!("delete it"));
    let texts = with(title.clone(), "/entry/options/0/summary", json!("gone"));
    let class = "/entry/options/0/irreversible_class";
    let rows = "/entry/options/0/rows";
    let all = with(with(texts, class, json!("user-data")), rows, json!([]));
    let row_text = with(
        first.clone(),
        "/entry/options/0/rows/0/text",
        json!("Delete."),
    );
    let cases = [
        (title, "`title`"),
        (
            with(first.clone(), "/entry/options/0/summary", json!("gone")),
            "`summary`",
        ),
        (row_text, "`rows`"),
        (with(first.clone(), rows, json!([{"key": 1}])), "`rows`"),
        (all, "`title`, `summary`, `rows`"),
    ];
    for (changed, fields) in cases {
        let decisions = draft(&mut ordered(), "D-1", 2, &changed);
        assert_eq!(refused(&decisions), Some(refusal(fields).as_str()));
    }

    // The grade, its reason, the days and the other options may change.
    let mut second = with(
        first.clone(),
        "/entry/options/0/reversibility",
        json!("moderate"),
    );
    second = with(second, "/entry/options/0/why", json!("it was built on"));
    second = with(second, "/entry/options/0/effort_days", json!(3));
    second = with(second, "/entry/options/1/title", json!("another way"));
    let mut sim = ordered();
    let decisions = draft(&mut sim, "D-1", 2, &second);
    assert_eq!(refused(&decisions), None);

    give(&mut sim, answered("D-1", 2, "A", Person::User));
    let (draft_no, option) = decision(&sim).ruled_option().expect("a ruling");
    assert_eq!((draft_no, option.reversibility), (1, Grade::Easy));
}

/// F2-J88. The drafter is the one who can find that a default cannot be undone.
#[test]
fn a_new_draft_can_say_that_the_default_is_irreversible() {
    let first = [
        full_option("A", "easy", &[row_of("r1", &[])]),
        full_option("B", "easy", &[]),
    ];
    let first = json!({"entry": entry_of(&first)});
    let mut sim = asked();
    draft(&mut sim, "D-1", 1, &first);
    let mut jobs = sim.state.jobs.values();
    let of_task = jobs.find(|job| matches!(job.owner, Owner::Task { .. }));
    let job = of_task.expect("the job of T-1").job_id.0;
    sim.start(at(job, 1));
    give(&mut sim, fundamental_by(Person::Driver));
    give(&mut sim, redraft_by(Person::Driver));
    let class = "/entry/options/0/irreversible_class";

    let decisions = draft(&mut sim, "D-1", 2, &with(first, class, json!("user-data")));

    assert_eq!(refused(&decisions), None);
    let by = MarkedBy::Drafter { draft_no: 2 };
    let mark = decision(&sim).irreversible.as_ref().expect("the mark");
    assert_eq!(mark.by, by);
    let mut alerts = sim.state.alerts.iter();
    let is_told = |kind| kind == AlertKind::IrreversibleInForce;
    let alert = alerts.find(|alert| is_told(alert.kind)).expect("the alert");
    assert!(alert.detail.starts_with("T-1 runs with the default of D-1"));
}

/// Nobody can answer a draft that comes after a later one, so it can say what it
/// likes of the option of the ruling.
#[test]
fn a_late_draft_can_change_the_option_of_a_ruling() {
    let mut sim = defaulted_once();
    give(&mut sim, fundamental_by(Person::Driver));
    give(&mut sim, redraft_by(Person::User));
    let late = start_drafter(&mut sim, "D-1", 2);
    give(&mut sim, redraft_by(Person::User));
    draft(&mut sim, "D-1", 3, &offers(&["A", "B"]));
    let changed = with(
        offers(&["A", "B"]),
        "/entry/options/0/title",
        json!("delete it"),
    );

    let decisions = sim.input(drafter_result(late, &changed));

    assert_eq!(refused(&decisions), None);
    assert!(decision(&sim).drafts.contains_key(&2));
}

/// F2-J78 through the commands: the answer names the option of the default that a mark
/// stopped, also after a redraft, and the user can give that answer.
#[test]
fn the_user_can_answer_after_a_default_a_mark_and_a_redraft() {
    for by in PEOPLE {
        let mut sim = defaulted_once();
        give(&mut sim, fundamental_by(Person::Driver));
        give(&mut sim, redraft_by(by));

        let without = draft(&mut sim, "D-1", 2, &offers(&["B", "C"]));
        let missing =
            "there is no option \"A\", which a new draft has to keep under this `id`".to_owned();
        assert_eq!(refused(&without), Some(missing.as_str()));
        draft(&mut sim, "D-1", 2, &offers(&["B", "C", "A"]));

        assert_eq!(
            sim.state.standing(&"D-1".into(), Person::User),
            "D-1 is the user's decision, because it sets the direction (fundamental). Option \"A\" \
             was the default of D-1, and it waits for the user's answer. It is open. To keep option \
             \"A\", run `core decision answer D-1 --draft 2 --option A`. To choose another one \
             later, leave D-1 open"
        );
        give(&mut sim, answered("D-1", 2, "A", Person::User));
        assert!(decision(&sim).is_closed());
    }
}

// ---------- every order of commands and real drafts ----------

/// The drafter jobs by the number of their draft.
fn drafters(sim: &Sim) -> BTreeMap<u32, &state::Job> {
    let jobs = sim.state.jobs.values();
    jobs.filter_map(|job| match &job.owner {
        Owner::Own { job: taskless, .. } => Some((taskless.work.draft()?.draft_no, job)),
        Owner::Task { .. } => None,
    })
    .collect()
}

fn pick<T: Copy>(dice: &mut Dice, from: &[T]) -> T {
    from[usize::try_from(dice.below(from.len() as u64)).expect("small")]
}

fn some_entry(dice: &mut Dice) -> Value {
    let mut ids = vec!["A", "B", "C", "D"];
    while ids.len() > 2 && dice.below(2) == 0 {
        ids.remove(usize::try_from(dice.below(ids.len() as u64)).expect("small"));
    }
    let options: Vec<Value> = ids
        .iter()
        .map(|id| {
            let grade = [
                "easy",
                "easy",
                "easy",
                "moderate",
                "moderate",
                "fundamental",
            ];
            let mut option = full_option(id, pick(dice, &grade), &[]);
            if dice.below(24) == 0 {
                option["irreversible_class"] = json!("paid");
            }
            option
        })
        .collect();
    json!({"entry": entry_of(&options)})
}

fn ids_of(result: &Value) -> BTreeSet<String> {
    let options = result["entry"]["options"].as_array().expect("options");
    let ids = options.iter().map(|option| option["id"].as_str());
    ids.map(|id| id.expect("an id").to_owned()).collect()
}

type Tally = BTreeMap<&'static str, u32>;

/// A life of D-1, with what the test knows of it by itself.
struct Walk {
    seed: u64,
    dice: Dice,
    sim: Sim,
    ordered_by: BTreeMap<u32, Person>,
    /// Whether a default was ever applied, always with an option of no class.
    ruling: Option<OptionId>,
    offered: BTreeMap<u32, BTreeSet<String>>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        Self {
            seed,
            dice: Dice(seed),
            sim: asked(),
            ordered_by: BTreeMap::new(),
            ruling: None,
            offered: BTreeMap::new(),
        }
    }

    fn step(&mut self, tally: &mut Tally) {
        let before = decision(&self.sim).clone();
        match self.dice.below(10) {
            0 => self.mark(),
            1..=3 => self.order(&before, tally),
            4..=7 if matches!(before.whose(), Whose::Unrated(RatingJob::Judge { .. })) => {
                self.judge(&before, tally);
            }
            _ => self.drafter(&before, tally),
        }
        let after = decision(&self.sim);
        if after.state == DecisionState::Defaulted && before.state != DecisionState::Defaulted {
            let (_, entry) = after.newest_draft().expect("a default has a draft");
            self.ruling = Some(entry.recommended.clone());
            *tally.entry("defaulted").or_default() += 1;
        }
        self.check(&before, tally);
    }

    /// The judge of the draft that is judged now ends.
    fn judge(&mut self, before: &Decision, tally: &mut Tally) {
        let Whose::Unrated(RatingJob::Judge { draft_no }) = before.whose() else {
            return;
        };
        let word = pick(&mut self.dice, &["agree", "agree", "disagree"]);
        judge_draft(&mut self.sim, "D-1", draft_no, &verdict(word, "moderate"));
        *tally.entry("judged").or_default() += 1;
    }

    fn mark(&mut self) {
        let of: [fn(DecisionMarked) -> EventBody; 2] = [
            EventBody::DecisionMarkedFundamental,
            EventBody::DecisionMarkedIrreversible,
        ];
        let of = pick(&mut self.dice, &of);
        let mark = of(marked("D-1", "x", pick(&mut self.dice, &PEOPLE)));
        if self.sim.state.admit(&mark).is_ok() {
            self.sim.input(mark);
        }
    }

    fn order(&mut self, before: &Decision, tally: &mut Tally) {
        let by = pick(&mut self.dice, &PEOPLE);
        let order = redraft_by(by);
        let newest = drafters(&self.sim)[&before.drafts_ordered].state;
        let is_to_come =
            newest != JobState::Failed && !self.offered.contains_key(&before.drafts_ordered);
        let is_the_users = self.ordered_by.get(&before.drafts_ordered) == Some(&Person::User);
        let has_to_wait = is_to_come && (self.offered.is_empty() || is_the_users);
        let is_refused =
            before.state == DecisionState::Defaulted || (by == Person::Driver && has_to_wait);
        assert_eq!(self.sim.state.admit(&order).is_err(), is_refused);
        if is_refused && has_to_wait && is_the_users && !self.offered.is_empty() {
            *tally.entry("the user's order stands").or_default() += 1;
        }
        if is_refused {
            *tally.entry("order refused").or_default() += 1;
        } else {
            self.sim.input(order);
            self.ordered_by.insert(before.drafts_ordered + 1, by);
            *tally.entry("ordered").or_default() += 1;
        }
    }

    /// One of the runs starts, dies or brings a draft.
    fn drafter(&mut self, before: &Decision, tally: &mut Tally) {
        let live: Vec<_> = drafters(&self.sim)
            .into_iter()
            .filter_map(|(draft_no, job)| {
                let attempt = job.attempts.last().filter(|a| a.state.is_live())?;
                let is_running = attempt.state == state::AttemptState::Running;
                Some((draft_no, at(job.job_id.0, attempt.no), is_running))
            })
            .collect();
        if live.is_empty() {
            return;
        }
        let (draft_no, at, is_running) = pick(&mut self.dice, &live);
        if !is_running {
            self.sim.start(at);
            return;
        }
        if self.dice.below(4) == 0 {
            self.sim.input(death(at, Cause::InvalidResult));
        } else {
            self.bring(before, draft_no, at, tally);
        }
        if draft_no != before.drafts_ordered {
            let ended = drafters(&self.sim)[&draft_no].state;
            assert!(matches!(ended, JobState::Cancelled | JobState::Succeeded));
        }
    }

    fn bring(&mut self, before: &Decision, draft_no: u32, at: AttemptRef, tally: &mut Tally) {
        let mut result = some_entry(&mut self.dice);
        let options = result["entry"]["options"].as_array_mut().expect("options");
        for option in options {
            let is_ruled = self.ruling.as_ref().is_some_and(|id| option["id"] == *id.0);
            match self.dice.below(5) {
                0 | 1 if is_ruled => option["summary"] = json!("something else"),
                2 | 3 if is_ruled => option["irreversible_class"] = json!("paid"),
                _ => {}
            }
        }
        let ids = ids_of(&result);
        self.sim.input(drafter_result(at, &result));

        let is_posted = decision(&self.sim).drafts.contains_key(&draft_no);
        let has_to_keep = before.whose() == Whose::User
            && self.ordered_by.get(&draft_no) == Some(&Person::Driver)
            && self.offered.range(draft_no..).next().is_none();
        let last = self.offered.values().next_back();
        if has_to_keep && last.is_some_and(|last| !last.is_subset(&ids)) {
            assert!(!is_posted, "draft {draft_no} of seed {}", self.seed);
            *tally.entry("an option was missing").or_default() += 1;
        }
        let is_the_last = self.offered.range(draft_no..).next().is_none();
        let options = result["entry"]["options"].as_array().expect("options");
        let ruled = options
            .iter()
            .find(|option| self.ruling.as_ref().is_some_and(|id| option["id"] == *id.0));
        if is_the_last && ruled.is_some_and(|option| option["summary"] == "something else") {
            assert!(!is_posted, "draft {draft_no} of seed {}", self.seed);
            *tally.entry("the ruling was changed").or_default() += 1;
        }
        if is_posted && ruled.is_some_and(|option| option["irreversible_class"] != Value::Null) {
            assert!(decision(&self.sim).irreversible.is_some());
            *tally.entry("the ruling got a class").or_default() += 1;
        }
        if is_posted {
            self.offered.insert(draft_no, ids);
            let is_late = draft_no != before.drafts_ordered;
            let what = if is_late { "late" } else { "posted" };
            *tally.entry(what).or_default() += 1;
        }
    }

    fn check(&self, before: &Decision, tally: &mut Tally) {
        let (seed, after) = (self.seed, decision(&self.sim));
        assert!(after.fundamental.is_some() || before.fundamental.is_none());
        assert!(after.irreversible.is_some() || before.irreversible.is_none());
        // So a new draft can add a class to it, and never take one away.
        let ruled = after.ruled_option();
        assert!(ruled.is_none_or(|(_, option)| option.irreversible_class.is_none()));
        let jobs = drafters(&self.sim);
        assert_eq!(jobs.len(), 1 + self.ordered_by.len());
        for job in jobs.range(..after.drafts_ordered).map(|(_, job)| job) {
            let last = job.attempts.last();
            let is_told_to_end = last.is_some_and(|last| last.kill_ordered.is_some());
            assert!(job.state != JobState::Active || is_told_to_end, "{seed}");
        }
        // The user can answer the newest draft, whichever it is.
        if let Some((draft_no, entry)) = after.newest_draft() {
            let mut answers = entry
                .options
                .iter()
                .map(|option| answered("D-1", draft_no, &option.id.0, Person::User));
            let is_taken = answers.any(|answer| self.sim.state.admit(&answer).is_ok());
            assert!(
                is_taken,
                "nobody can answer draft {draft_no} of seed {seed}"
            );
            *tally.entry("the user can answer").or_default() += 1;
        }
    }
}

/// The user's safeguard over whole lives of a decision, with what the drafters bring:
/// late, bad, or never.
#[test]
fn whatever_the_drafters_bring_no_order_of_the_driver_takes_an_option_or_a_mark() {
    let mut tally = Tally::new();
    for seed in 0..900 {
        let mut walk = Walk::new(seed);
        for _ in 0..24 {
            walk.step(&mut tally);
        }
    }
    let reached: Vec<&str> = tally.keys().copied().collect();
    assert_eq!(
        reached,
        [
            "an option was missing",
            "defaulted",
            "judged",
            "late",
            "order refused",
            "ordered",
            "posted",
            "the ruling got a class",
            "the ruling was changed",
            "the user can answer",
            "the user's order stands",
        ]
    );
    assert!(tally.values().all(|times| *times >= 50), "{tally:?}");
}
