//! Flow 2: how each event of a decision folds, whose a decision is, and that
//! an event out of order changes nothing.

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

/// `state` with `events` folded in, and no rule run.
fn then(state: &State, events: &[EventBody]) -> State {
    let mut after = state.clone();
    for body in events {
        after.apply(&Event {
            seq: after.last_seq + 1,
            recorded_at: after.now,
            actor: Actor::Core,
            idem_key: None,
            body: body.clone(),
        });
    }
    after
}

fn after(events: &[EventBody]) -> State {
    then(&State::default(), events)
}

fn assert_ignored(state: &State, body: EventBody) {
    let mut expected = state.clone();
    expected.last_seq += 1;
    let name = body.type_name();
    assert_eq!(then(state, &[body]), expected, "{name} changes nothing");
}

fn d<'s>(state: &'s State, id: &str) -> &'s Decision {
    &state.decisions[&DecisionId::from(id)]
}

fn needs(state: &State, task: u64) -> Vec<&str> {
    let needs = state.tasks[&TaskId(task)].needs.iter();
    needs.map(|need| need.0.as_str()).collect()
}

fn row(n: u64, needs: &[&str]) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        needs: needs.iter().map(|need| DecisionId::from(*need)).collect(),
        ..task(n, Priority::P2)
    })
}

fn fundamental(reason: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked("D-1", reason, Person::Driver))
}

fn irreversible(reason: &str) -> EventBody {
    EventBody::DecisionMarkedIrreversible(marked("D-1", reason, Person::User))
}

fn mark(by: MarkedBy, reason: &str) -> Mark {
    let reason = reason.to_owned();
    Mark { by, reason }
}

/// D-1 with the default A of an `easy` draft, carried by T-4.
fn default_in_force() -> State {
    let tasks = vec![TaskId(4)];
    after(&[
        raised("D-1"),
        drafted("D-1", 1, &[option("A", "easy"), option("B", "moderate")]),
        defaulted("D-1", 1, "A"),
        carried("D-1", 1, "A", CarriedBy::Tasks { tasks }),
    ])
}

/// Flow 2 §1.2, the table "whose decision it is" and the ways into each field.
#[test]
fn a_decision_is_the_users_the_drivers_or_waits_for_the_job_that_rates_it() {
    let agree = |n, draft_no, rated| judged(n, "D-1", draft_no, Agreement::Agree, Some(rated));
    let easy = || drafted("D-1", 1, &[option("A", "easy"), option("B", "easy")]);
    let moderate = || drafted("D-1", 1, &[option("A", "moderate"), option("B", "easy")]);
    let drafter = |draft_no| Whose::Unrated(RatingJob::Drafter { draft_no });
    let judge = |draft_no| Whose::Unrated(RatingJob::Judge { draft_no });
    let table = [
        ("no draft", vec![], drafter(1)),
        ("easy", vec![easy()], Whose::Driver),
        ("moderate", vec![moderate()], judge(1)),
        (
            "moderate and judged",
            vec![moderate(), agree(1, 1, Rating::Moderate)],
            Whose::Driver,
        ),
        (
            "the pass failed",
            vec![moderate(), judged(1, "D-1", 1, Agreement::Failed, None)],
            Whose::Driver,
        ),
        (
            "recommends a fundamental option",
            vec![drafted(
                "D-1",
                1,
                &[option("A", "fundamental"), option("B", "easy")],
            )],
            Whose::User,
        ),
        (
            "has a fundamental option",
            vec![drafted(
                "D-1",
                1,
                &[option("A", "easy"), option("B", "fundamental")],
            )],
            Whose::Driver,
        ),
        (
            "has an option of a class",
            vec![drafted(
                "D-1",
                1,
                &[option("A", "easy"), option_of_class("B", "easy", "paid")],
            )],
            Whose::User,
        ),
        (
            "rated fundamental",
            vec![moderate(), agree(1, 1, Rating::Fundamental)],
            Whose::User,
        ),
        (
            "rated irreversible",
            vec![moderate(), agree(1, 1, Rating::Irreversible)],
            Whose::User,
        ),
        ("marked fundamental", vec![fundamental("x")], Whose::User),
        ("marked irreversible", vec![irreversible("x")], Whose::User),
        (
            "a new draft is ordered",
            vec![easy(), redraft("D-1")],
            drafter(2),
        ),
        (
            "the new draft is in, and the pass on the old one runs",
            vec![
                moderate(),
                redraft("D-1"),
                drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]),
            ],
            judge(1),
        ),
        (
            "both are missing",
            vec![moderate(), redraft("D-1")],
            drafter(2),
        ),
        (
            "closed before its first draft",
            vec![withdrawn("D-1")],
            Whose::Driver,
        ),
        (
            "closed by the user",
            vec![
                fundamental("x"),
                easy(),
                answered("D-1", 1, "A", Person::User),
            ],
            Whose::User,
        ),
    ];

    for (name, events, expected) in table {
        let state = then(&after(&[raised("D-1")]), &events);
        assert_eq!(d(&state, "D-1").whose(), expected, "{name}");
    }
}

#[test]
fn a_question_is_raised_once_and_keeps_its_place_in_the_list() {
    let state = after(&[raised("D-2"), raised("D-1")]);

    let decision = d(&state, "D-1");
    assert_eq!(decision.asked, question("D-1"));
    assert_eq!((decision.raised_seq, decision.drafts_ordered), (2, 1));
    assert_eq!(decision.state, DecisionState::Raised);
    let again = DecisionRaised {
        question: words("another one"),
        ..question("D-1")
    };
    assert_ignored(&state, EventBody::DecisionRaised(again));
}

/// Flow 2 §8 and F2-J8: either mark hands a default to the user.
#[test]
fn a_mark_suspends_a_default_and_a_second_mark_changes_neither_word() {
    let before = default_in_force();
    assert_eq!(d(&before, "D-1").state, DecisionState::Defaulted);
    let ruling = d(&before, "D-1").in_force().unwrap().clone();
    assert_eq!(
        ruling,
        Ruling {
            ruling_no: 1,
            option_id: "A".into(),
            draft_no: 1,
            source: RulingSource::Default { judgment_id: None },
            carried_by: Some(CarriedBy::Tasks {
                tasks: vec![TaskId(4)]
            }),
            suspended: false,
        }
    );

    let once = then(&before, &[fundamental("it sets the store")]);

    let decision = d(&once, "D-1");
    assert_eq!(decision.state, DecisionState::Open);
    assert_eq!(decision.in_force(), None);
    let suspended = Ruling {
        suspended: true,
        ..ruling
    };
    assert_eq!(decision.ruling, Some(suspended));
    let by_driver = Some(mark(MarkedBy::Driver, "it sets the store"));
    assert_eq!(decision.fundamental, by_driver);
    let user = marked("D-1", "again", Person::User);
    assert_ignored(&once, EventBody::DecisionMarkedFundamental(user));

    let both = then(&once, &[irreversible("it spends money")]);
    assert_eq!(d(&both, "D-1").fundamental, by_driver);
    assert_eq!(
        d(&both, "D-1").irreversible,
        Some(mark(MarkedBy::User, "it spends money"))
    );
    assert_eq!(
        d(&then(&before, &[irreversible("x")]), "D-1").in_force(),
        None
    );
}

/// F2-J15: a default that a steer left in force while the decision is `held`.
#[test]
fn a_mark_suspends_the_default_of_a_held_decision_and_leaves_it_held() {
    let mut state = default_in_force();
    let held = DecisionState::Held { until: TaskId(9) };
    let decision = state.decisions.get_mut(&DecisionId::from("D-1")).unwrap();
    decision.state = held.clone();
    assert!(decision.in_force().is_some());

    let after = then(&state, &[fundamental("x")]);

    assert_eq!(d(&after, "D-1").state, held);
    assert_eq!(d(&after, "D-1").in_force(), None);
    assert_ignored(&state, defaulted("D-1", 1, "B"));
    assert_ignored(&state, redraft("D-1"));
}

#[test]
fn a_new_draft_clears_neither_field_and_lowers_no_fundamental_grade() {
    let first = [
        option("A", "easy"),
        option("B", "fundamental"),
        option_of_class("C", "easy", "user-data"),
    ];
    let second = [option("B", "easy"), option("A", "moderate")];
    let one = after(&[raised("D-1"), drafted("D-1", 1, &first), redraft("D-1")]);

    let two = then(&one, &[drafted("D-1", 2, &second)]);

    let by = |draft_no| MarkedBy::Drafter { draft_no };
    let classed = Some(mark(by(1), "C is easy"));
    assert_eq!(d(&one, "D-1").fundamental, None);
    assert_eq!(d(&one, "D-1").irreversible, classed);
    let decision = d(&two, "D-1");
    assert_eq!(decision.irreversible, classed);
    assert_eq!(decision.fundamental, Some(mark(by(1), "B is fundamental")));
    let grades = [(1, "A"), (1, "B"), (2, "A"), (2, "B"), (2, "C"), (3, "A")];
    assert_eq!(
        grades.map(|(draft_no, id)| decision.grade(draft_no, &id.into())),
        [
            Some(Grade::Easy),
            Some(Grade::Fundamental),
            Some(Grade::Moderate),
            Some(Grade::Fundamental),
            None,
            None,
        ]
    );
}

/// Two drafter jobs run at once after a redraft of a `raised` decision.
#[test]
fn a_draft_that_comes_after_the_next_one_counts_and_is_not_the_newest() {
    let two = after(&[
        raised("D-1"),
        redraft("D-1"),
        drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]),
    ]);
    assert_eq!(d(&two, "D-1").state, DecisionState::Open);
    assert_eq!(d(&two, "D-1").whose(), Whose::Driver);
    let first = |grade_of_a| {
        let options = [option("B", "easy"), option("A", grade_of_a)];
        then(&two, &[drafted("D-1", 1, &options)])
    };

    let harmless = first("moderate");
    let graded = first("fundamental");

    let again = drafted("D-1", 1, &[option_of_class("Z", "easy", "paid")]);
    assert_ignored(&harmless, again);
    let numbers: Vec<u32> = d(&harmless, "D-1").drafts.keys().copied().collect();
    assert_eq!(numbers, [1, 2]);
    assert_eq!(d(&harmless, "D-1").whose(), Whose::Driver);
    assert_eq!(
        d(&graded, "D-1").fundamental,
        Some(mark(MarkedBy::Drafter { draft_no: 1 }, "A is fundamental"))
    );
}

/// The option of an earlier recommendation is graded up, and is no longer
/// recommended: the decision stays the driver's (§1.2).
#[test]
fn a_later_grade_of_an_option_that_is_no_longer_recommended_marks_nothing() {
    let state = after(&[
        raised("D-1"),
        drafted("D-1", 1, &[option("A", "easy"), option("B", "easy")]),
        redraft("D-1"),
        drafted("D-1", 2, &[option("B", "easy"), option("A", "fundamental")]),
    ]);

    assert_eq!(d(&state, "D-1").whose(), Whose::Driver);
}

#[test]
fn the_rating_of_an_old_draft_counts_and_the_first_verdict_on_a_draft_stays() {
    let state = after(&[
        raised("D-1"),
        drafted("D-1", 1, &[option("A", "moderate"), option("B", "easy")]),
        redraft("D-1"),
        drafted("D-1", 2, &[option("B", "easy"), option("A", "easy")]),
        judged(7, "D-1", 1, Agreement::Disagree, Some(Rating::Irreversible)),
        judged(8, "D-1", 1, Agreement::Agree, Some(Rating::Easy)),
    ]);

    let decision = d(&state, "D-1");
    let by = MarkedBy::Judge {
        draft_no: 1,
        judgment_id: JudgmentId(7),
    };
    assert_eq!(decision.irreversible, Some(mark(by, "read the store")));
    assert_eq!(decision.fundamental, None);
    let verdicts: Vec<_> = decision
        .drafts
        .values()
        .map(|draft| draft.verdict)
        .collect();
    assert_eq!(verdicts, [Some(JudgmentId(7)), None]);
    assert_eq!(state.judgments.len(), 2);
}

#[test]
fn only_the_drivers_own_decision_takes_a_default() {
    let options = [option("A", "moderate"), option("B", "easy")];
    let unrated = after(&[raised("D-1"), drafted("D-1", 1, &options)]);
    let users = then(&unrated, &[fundamental("x")]);
    let agreed = then(
        &unrated,
        &[judged(
            1,
            "D-1",
            1,
            Agreement::Agree,
            Some(Rating::Moderate),
        )],
    );

    assert_ignored(&unrated, defaulted("D-1", 1, "A"));
    assert_ignored(&users, defaulted("D-1", 1, "A"));
    assert_ignored(&agreed, defaulted("D-1", 1, "Z"));
    assert_ignored(&agreed, defaulted("D-1", 2, "A"));
    let state = then(&agreed, &[defaulted("D-1", 1, "A")]);
    assert_eq!(d(&state, "D-1").state, DecisionState::Defaulted);
}

/// F2-J31: a ruling has the number that its rows name.
#[test]
fn an_answer_keeps_the_ruling_of_the_same_option_and_numbers_another_one() {
    let suspended = then(&default_in_force(), &[fundamental("x")]);

    let same = then(&suspended, &[answered("D-1", 1, "A", Person::User)]);
    let other = then(&suspended, &[answered("D-1", 1, "B", Person::User)]);

    let source = RulingSource::Answer {
        by: Person::User,
        note: Some(words("keep it small")),
    };
    let ruling = |ruling_no, option_id: &str, carried_by| Ruling {
        ruling_no,
        option_id: option_id.into(),
        draft_no: 1,
        source: source.clone(),
        carried_by,
        suspended: false,
    };
    let tasks = vec![TaskId(4)];
    assert_eq!(
        d(&same, "D-1").in_force(),
        Some(&ruling(1, "A", Some(CarriedBy::Tasks { tasks })))
    );
    assert_eq!(d(&other, "D-1").in_force(), Some(&ruling(2, "B", None)));
    for state in [&same, &other] {
        let answered = DecisionState::Answered { no_option: None };
        assert_eq!(d(state, "D-1").state, answered);
    }
    let work_only =
        |ruling_no, option_id| carried("D-1", ruling_no, option_id, CarriedBy::WorkOnly);
    assert_ignored(&other, work_only(1, "B"));
    assert_ignored(&other, work_only(2, "A"));
    let done = then(&other, &[work_only(2, "B")]);
    assert_eq!(
        d(&done, "D-1").in_force().unwrap().carried_by,
        Some(CarriedBy::WorkOnly)
    );
}

/// F2-J19: a duplicate hands both fields to the decision that replaces it, and
/// the needs on it follow (F2-J10).
#[test]
fn a_superseded_decision_hands_over_its_fields_and_the_needs_on_it() {
    let state = after(&[
        raised("D-1"),
        fundamental("it sets the store"),
        irreversible("it spends money"),
        raised("D-2"),
        drafted("D-2", 1, &[option("A", "easy"), option("B", "easy")]),
        defaulted("D-2", 1, "A"),
        row(1, &["D-1", "D-3"]),
        row(2, &["D-2", "D-1"]),
        row(3, &["D-3"]),
        superseded("D-1", "D-2"),
    ]);

    let (old, new) = (d(&state, "D-1"), d(&state, "D-2"));
    assert_eq!(
        old.state,
        DecisionState::Answered {
            no_option: Some(NoOption::Closed(ClosedAs::Superseded { by: "D-2".into() }))
        }
    );
    assert_eq!(old.in_force(), None);
    assert_eq!(
        new.fundamental,
        Some(mark(MarkedBy::Driver, "it sets the store"))
    );
    assert_eq!(
        new.irreversible,
        Some(mark(MarkedBy::User, "it spends money"))
    );
    assert_eq!((&new.state, new.in_force()), (&DecisionState::Open, None));
    assert_eq!(needs(&state, 1), ["D-3", "D-2"]);
    assert_eq!(needs(&state, 2), ["D-2"]);
    assert_eq!(needs(&state, 3), ["D-3"]);
}

/// An answer stands: a field that a duplicate brings suspends no ruling of a
/// closed decision.
#[test]
fn a_duplicate_of_an_answered_decision_leaves_the_answer_in_force() {
    let state = after(&[
        raised("D-1"),
        fundamental("x"),
        raised("D-2"),
        drafted("D-2", 1, &[option("A", "easy"), option("B", "easy")]),
        answered("D-2", 1, "A", Person::User),
        row(1, &["D-1"]),
        superseded("D-1", "D-2"),
    ]);

    assert!(d(&state, "D-2").in_force().is_some());
    assert_eq!(d(&state, "D-2").whose(), Whose::User);
    assert_eq!(needs(&state, 1), ["D-2"]);
}

/// F2-J10: a row that comes later names a decision that closed before.
#[test]
fn a_need_on_a_superseded_decision_leads_to_the_one_that_replaced_it() {
    let mut state = after(&[
        raised("D-1"),
        raised("D-2"),
        raised("D-3"),
        superseded("D-1", "D-2"),
        superseded("D-2", "D-3"),
    ]);
    let needed = |state: &State, id: &str| {
        let decision = state.needed_decision(&id.into());
        decision.map(|decision| decision.asked.decision_id.0.clone())
    };

    let found = ["D-1", "D-2", "D-3", "D-9"].map(|id| needed(&state, id));
    let withdrawn = then(&state, &[withdrawn("D-3")]);

    let last = Some("D-3".to_owned());
    assert_eq!(found, [last.clone(), last.clone(), last.clone(), None]);
    assert_eq!(needed(&withdrawn, "D-1"), last);
    // No event closes a ring.
    let ring = state.decisions[&DecisionId::from("D-1")].state.clone();
    let third = state.decisions.get_mut(&DecisionId::from("D-3")).unwrap();
    third.state = ring;
    assert_eq!(needed(&state, "D-1"), None);
}

#[test]
fn a_decision_that_closes_with_no_option_is_needed_by_nobody() {
    let state = after(&[raised("D-1"), row(1, &["D-1", "D-3"])]);

    let gone = then(&state, &[withdrawn("D-1")]);
    let dropped = then(&state, &[closed("D-1", ClosedAs::OriginalDropped)]);

    assert_eq!(needs(&gone, 1), ["D-3"]);
    assert_eq!(needs(&dropped, 1), ["D-3"]);
    let answered = |how| DecisionState::Answered {
        no_option: Some(how),
    };
    let how = NoOption::Withdrawn {
        by: Person::Driver,
        reason: words("no longer asked"),
    };
    assert_eq!(d(&gone, "D-1").state, answered(how));
    assert_eq!(
        d(&dropped, "D-1").state,
        answered(NoOption::Closed(ClosedAs::OriginalDropped))
    );
    // A close ends a default too (§7.1), and a withdrawal does not.
    let default = default_in_force();
    assert_ignored(&default, withdrawn("D-1"));
    let ended = then(&default, &[closed("D-1", ClosedAs::RulingReplaced)]);
    assert_eq!(d(&ended, "D-1").ruling, None);
}

/// Every event of the catalogue on a decision that does not fit it.
#[test]
fn an_event_out_of_order_changes_nothing() {
    let easy = [option("A", "easy"), option("B", "easy")];
    let raised_only = after(&[raised("D-1"), row(1, &["D-1"])]);
    let answered_once = then(
        &raised_only,
        &[
            drafted("D-1", 1, &easy),
            answered("D-1", 1, "A", Person::Driver),
        ],
    );
    let to_closed = [
        raised("D-1"),
        redraft("D-1"),
        drafted("D-1", 1, &[option_of_class("A", "easy", "paid")]),
        defaulted("D-1", 1, "B"),
        answered("D-1", 1, "B", Person::User),
        fundamental("late"),
        irreversible("late"),
        withdrawn("D-1"),
        closed("D-1", ClosedAs::OriginalDropped),
        closed("D-1", ClosedAs::RulingReplaced),
    ];
    for body in to_closed {
        assert_ignored(&answered_once, body);
    }
    let to_unknown = [
        redraft("D-9"),
        drafted("D-9", 1, &easy),
        defaulted("D-9", 1, "A"),
        answered("D-9", 1, "A", Person::User),
        carried("D-9", 1, "A", CarriedBy::WorkOnly),
        EventBody::DecisionMarkedFundamental(marked("D-9", "x", Person::User)),
        EventBody::DecisionMarkedIrreversible(marked("D-9", "x", Person::User)),
        withdrawn("D-9"),
        superseded("D-9", "D-1"),
        // To replace D-1 by itself, or by one that can never have a ruling.
        superseded("D-1", "D-1"),
        superseded("D-1", "D-9"),
        // Before its first draft.
        defaulted("D-1", 1, "A"),
        answered("D-1", 1, "A", Person::User),
        carried("D-1", 1, "A", CarriedBy::WorkOnly),
        // Drafts that nobody ordered.
        drafted("D-1", 0, &easy),
        drafted("D-1", 2, &easy),
        flagged(1, "no such judgment"),
    ];
    for body in to_unknown {
        assert_ignored(&raised_only, body);
    }
    let withdrawn_2 = then(&raised_only, &[raised("D-2"), withdrawn("D-2")]);
    assert_ignored(&withdrawn_2, superseded("D-1", "D-2"));
}

/// A verdict without a draft to judge is recorded, and marks nothing.
#[test]
fn a_verdict_that_comes_too_late_is_only_recorded() {
    let verdict =
        |n, id, draft_no| judged(n, id, draft_no, Agreement::Agree, Some(Rating::Fundamental));
    let before = after(&[raised("D-1"), raised("D-2"), withdrawn("D-2")]);

    let state = then(
        &before,
        &[
            verdict(1, "D-1", 1),
            verdict(2, "D-2", 1),
            verdict(3, "D-9", 1),
        ],
    );

    assert_eq!(state.decisions, before.decisions);
    assert_eq!(state.judgments.len(), 3);
}

#[test]
fn a_flag_stays_beside_its_judgment_and_the_first_one_stands() {
    let judged = after(&[
        judged(1, "D-1", 1, Agreement::Unsure, Some(Rating::Easy)),
        flagged(1, "it read the wrong file"),
    ]);

    let flag = Flag {
        by: Person::User,
        reason: words("it read the wrong file"),
    };
    let expected = [(JudgmentId(1), flag)];
    assert_eq!(judged.judgment_flags, expected.into());
    assert_ignored(&judged, flagged(1, "another reason"));
}

/// A rule reads the draft that a decision waits for (`drafter.rs`) and the default
/// that applies (`gate.rs`), and nothing of a decision that waits for the user.
#[test]
fn the_rules_decide_nothing_about_a_draft_that_waits_for_the_user() {
    let sim = Sim::ready();
    let options = [option("A", "fundamental"), option("B", "easy")];
    let events = [raised("D-1"), drafted("D-1", 1, &options)];

    let state = then(&sim.state, &events);

    assert_eq!(decide(&state).unwrap(), decide(&sim.state).unwrap());
}

/// F2-J28: what comes in is measured, and what the log holds is not.
#[test]
fn a_text_over_its_limit_is_refused_when_it_comes_in_and_read_from_the_log() {
    let fits = "\u{e9}".repeat(3_999);
    let long = format!("{fits}x");
    let error = Words::new(long.clone()).unwrap_err();
    assert_eq!(words(&fits).len(), 7_998);
    assert_eq!(error.to_string(), "8001 bytes as JSON, at most 8000");
    let body = drafted("D-1", 1, &[option("A", "easy")]);
    let mut entry = body.to_envelope().payload["entry"].clone();
    let empty = entry.to_string().len();
    let mut of_size = |bytes: usize| {
        entry["detail_md"] = json!("x".repeat(bytes - empty));
        entry.clone()
    };
    let read = |entry| serde_json::from_value::<Entry>(entry).unwrap();
    assert!(BoundedEntry::new(read(of_size(128_000))).is_ok());
    let error = BoundedEntry::new(read(of_size(128_001))).unwrap_err();
    assert_eq!(error.to_string(), "128001 bytes as JSON, at most 128000");

    let mut question = raised("D-1").to_envelope();
    question.payload["question"] = json!(long);
    let mut draft = body.to_envelope();
    draft.payload["entry"] = of_size(128_001);
    let events = [question, draft].map(|stored| EventBody::from_envelope(stored).unwrap());
    let state = after(&events);

    let decision = d(&state, "D-1");
    assert_eq!(*decision.asked.question, long);
    assert_eq!(decision.drafts[&1].entry.detail_md.len(), 128_001 - empty);
    let json = serde_json::to_value(&state).unwrap();
    assert_eq!(serde_json::from_value::<State>(json).unwrap(), state);
}

/// `body` as the log keeps it, once it reads back as the same event.
fn stored(body: &EventBody) -> Value {
    let envelope = body.to_envelope();
    assert_eq!(&EventBody::from_envelope(envelope.clone()).unwrap(), body);
    envelope.payload
}

/// Flow 2 §4: what a drafter leaves out has its default.
#[test]
fn an_entry_is_stored_as_the_flow_writes_it() {
    let mut a = option_of_class("A", "easy", "security-model");
    a["rows"] = json!([
        {"key": "r1", "name": "n", "text": "t", "footprint": {"files": [], "area": "core"},
         "goal": "maintenance"},
        {"key": "r2", "kind": "worker", "name": "n", "text": "t",
         "footprint": {"files": [], "area": "core"}, "required_tags": ["gpu"],
         "deps": ["r1", "T-3"], "goal": "GL-3"},
    ]);

    let body = drafted("D-1", 1, &[a, option("B", "fundamental")]);

    let EventBody::DecisionPosted(posted) = &body else {
        panic!("a draft")
    };
    let [first, second] = posted.entry.options[0].rows.as_slice() else {
        panic!("two rows")
    };
    assert_eq!(
        (first.kind, &first.goal),
        (TaskKind::Worker, &RowGoal::Maintenance)
    );
    assert_eq!(second.goal, RowGoal::Goal("GL-3".into()));
    let entry = &stored(&body)["entry"];
    assert_eq!(
        entry["options"][0]["rows"][0],
        json!({"key": "r1", "kind": "worker", "name": "n", "text": "t",
               "footprint": {"files": [], "area": "core"}, "required_tags": [], "deps": [],
               "goal": "maintenance"})
    );
    assert_eq!(entry["options"][0]["rows"][1]["goal"], "GL-3");
    assert_eq!(entry["options"][0]["irreversible_class"], "security-model");
    assert_eq!(
        entry["options"][1],
        json!({"id": "B", "title": "a title", "summary": "a summary", "effort_days": 0.5,
               "reversibility": "fundamental", "why": "B is fundamental",
               "irreversible_class": null, "rows": []})
    );
    assert_eq!(
        entry["undo_plan"],
        json!({"files": ["src/a.rs"], "config": [], "knobs": [], "prs": [], "rows": []})
    );
}

/// Nothing checked a goal before goals had ids, so a log can hold any words.
#[test]
fn a_stored_draft_can_name_a_goal_that_nobody_made() {
    let mut a = option_of_class("A", "easy", "security-model");
    a["rows"] = json!([
        {"key": "r1", "name": "n", "text": "t", "footprint": {"files": [], "area": "core"},
         "goal": "the pricing goal"},
    ]);

    let body = drafted("D-1", 1, &[a, option("B", "fundamental")]);

    let EventBody::DecisionPosted(posted) = &body else {
        panic!("a draft")
    };
    assert_eq!(
        posted.entry.options[0].rows[0].goal,
        RowGoal::Goal("the pricing goal".into())
    );
    let entry = &stored(&body)["entry"];
    assert_eq!(entry["options"][0]["rows"][0]["goal"], "the pricing goal");
}

/// Flow 2 §10.
#[test]
fn the_events_of_a_decision_are_stored_as_the_flow_names_them() {
    let table = [
        (
            raised("D-1"),
            json!({"decision_id": "D-1", "source": "result",
                   "subject": {"kind": "task", "task_id": "T-1"}, "repo": REPO,
                   "question": "which store?", "context": "both are in use",
                   "options_seen": ["files"], "raised_by": {"job_id": "J-12", "attempt": 1},
                   "held_until": null}),
        ),
        (
            answered("D-1", 2, "B", Person::User),
            json!({"decision_id": "D-1", "draft_no": 2, "option_id": "B",
                   "note": "keep it small", "by": "user"}),
        ),
        (
            carried(
                "D-1",
                1,
                "A",
                CarriedBy::Tasks {
                    tasks: vec![TaskId(4)],
                },
            ),
            json!({"decision_id": "D-1", "ruling_no": 1, "option_id": "A",
                   "carried_by": {"kind": "tasks", "tasks": ["T-4"]},
                   "revert_tasks": [], "copies": []}),
        ),
        (
            superseded("D-1", "D-2"),
            json!({"decision_id": "D-1", "reason": "superseded", "by": "D-2"}),
        ),
        (
            redraft("D-1"),
            json!({"decision_id": "D-1", "by": "driver"}),
        ),
        (
            withdrawn("D-1"),
            json!({"decision_id": "D-1", "reason": "no longer asked", "by": "driver"}),
        ),
        (
            flagged(3, "wrong"),
            json!({"judgment_id": "V-3", "reason": "wrong", "by": "user"}),
        ),
        (
            judged(3, "D-1", 2, Agreement::Disagree, Some(Rating::Irreversible)),
            json!({"judgment_id": "V-3", "job_id": "J-30", "kind": "decision-default",
                   "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": 2},
                   "verdict": "disagree", "rated": "irreversible", "evidence": ["src/a.rs"],
                   "reason": "read the store"}),
        ),
    ];

    for (body, payload) in table {
        assert_eq!(stored(&body), payload);
    }

    let id = || DecisionId::from("D-2");
    let subject = DecisionSubject::Task { task_id: TaskId(1) };
    let tasks = vec![TaskId(4)];
    let names = [
        (json!(DecisionSource::Result), json!("result")),
        (json!(DecisionSource::Redesign), json!("redesign")),
        (json!(subject), json!({"kind": "task", "task_id": "T-1"})),
        (json!(IrreversibleClass::Outward), json!("outward")),
        (json!(IrreversibleClass::Paid), json!("paid")),
        (json!(IrreversibleClass::UserData), json!("user-data")),
        (
            json!(IrreversibleClass::SecurityModel),
            json!("security-model"),
        ),
        (json!(IrreversibleClass::Credentials), json!("credentials")),
        (
            json!(ClosedAs::Superseded { by: id() }),
            json!({"reason": "superseded", "by": "D-2"}),
        ),
        (
            json!(ClosedAs::OriginalDropped),
            json!({"reason": "original-dropped"}),
        ),
        (
            json!(ClosedAs::RulingReplaced),
            json!({"reason": "ruling-replaced"}),
        ),
        (
            json!(CarriedBy::Tasks { tasks }),
            json!({"kind": "tasks", "tasks": ["T-4"]}),
        ),
        (json!(CarriedBy::WorkOnly), json!({"kind": "work-only"})),
    ];
    for (stored, name) in names {
        assert_eq!(stored, name);
    }
}

/// Flow 2 §1.4 and flow 5 §5.3.
#[test]
fn the_judgments_of_a_drafter_and_an_investigator_are_stored_by_kind() {
    let payload = |judged: Judged| {
        assert_eq!(judged.reason(), "r");
        let mut payload = stored(&EventBody::JudgmentRecorded(JudgmentRecorded {
            judgment_id: JudgmentId(1),
            job_id: JobId(30),
            judged,
        }));
        let fields = payload.as_object_mut().unwrap();
        fields.retain(|name, _| !["judgment_id", "job_id"].contains(&name.as_str()));
        payload
    };
    let subject = DraftSubject {
        decision_id: "D-1".into(),
        draft_no: 1,
    };
    let found = |subject, verdict| {
        payload(Judged::Investigation {
            subject,
            verdict,
            evidence: bounded(vec!["J-12/1".to_owned()]),
            reason: words("r"),
            handoff: None,
        })
    };

    assert_eq!(
        payload(Judged::DecisionDraft {
            subject,
            verdict: Rating::Fundamental,
            reason: words("r"),
        }),
        json!({"kind": "decision-draft", "verdict": "fundamental", "reason": "r",
               "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": 1}})
    );
    assert_eq!(
        found(
            Investigated::Deaths {
                task_id: TaskId(1),
                job_id: JobId(12),
            },
            InvestigationVerdict::Infrastructure,
        ),
        json!({"kind": "investigation", "verdict": "infrastructure", "evidence": ["J-12/1"],
               "reason": "r",
               "subject": {"kind": "deaths", "task_id": "T-1", "job_id": "J-12"}})
    );
    assert_eq!(
        found(
            Investigated::Red {
                task_id: TaskId(1),
                repo: REPO.into(),
                pr: 7,
                head_sha: HEAD.into(),
            },
            InvestigationVerdict::NeedsRedesign,
        ),
        json!({"kind": "investigation", "verdict": "needs-redesign", "evidence": ["J-12/1"],
               "reason": "r",
               "subject": {"kind": "red", "task_id": "T-1", "repo": REPO, "pr": 7,
                           "head_sha": HEAD}})
    );
}

/// The projection stores the state as JSON.
#[test]
fn a_state_with_decisions_survives_json() {
    let state = then(
        &default_in_force(),
        &[
            fundamental("x"),
            redraft("D-1"),
            drafted("D-1", 2, &[option("A", "moderate"), option("B", "easy")]),
            judged(7, "D-1", 2, Agreement::Agree, Some(Rating::Irreversible)),
            flagged(7, "wrong"),
            raised("D-2"),
            withdrawn("D-2"),
            raised("D-3"),
            superseded("D-3", "D-1"),
            answered("D-1", 2, "B", Person::User),
        ],
    );

    let json = serde_json::to_value(&state).unwrap();

    assert_eq!(serde_json::from_value::<State>(json).unwrap(), state);
}
