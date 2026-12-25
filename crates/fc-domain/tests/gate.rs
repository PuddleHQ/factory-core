//! Flow 2 §5: the default gate. It is the one place where the core follows a
//! recommendation that no person chose, so these tests ask for the reason of each
//! default, and for nothing else to give one.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::{
    Dice, Sim, config_with_complex, decide_with_defaults, names, step_with_defaults, task,
};
use fc_domain::decision::*;
use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Folds one event in. No rule runs.
fn fold_in(state: &mut State, body: EventBody) {
    state.apply(&Event {
        seq: state.last_seq + 1,
        recorded_at: state.now,
        actor: Actor::Core,
        idem_key: None,
        body,
    });
}

/// A core whose log holds D-1 and `events`, before a rule has read them.
fn after(events: &[EventBody]) -> State {
    let mut state = Sim::ready().state;
    fold_in(&mut state, raised("D-1"));
    for body in events {
        fold_in(&mut state, body.clone());
    }
    state
}

/// The defaults that the next pass applies.
fn defaults(state: &State) -> Vec<EventBody> {
    let decisions = decide_with_defaults(state).unwrap();
    let of_the_gate = |decision: &EventBody| decision.type_name() == "decision.defaulted";
    decisions.into_iter().filter(of_the_gate).collect()
}

fn default_of(draft_no: u32, option: &str, judgment: Option<u64>) -> Vec<EventBody> {
    vec![EventBody::DecisionDefaulted(DecisionDefaulted {
        decision_id: "D-1".into(),
        draft_no,
        option_id: option.into(),
        judgment_id: judgment.map(JudgmentId),
    })]
}

/// Draft `draft_no` of D-1 with A, which it recommends, and B.
fn draft_of(draft_no: u32, a: &str, b: &str) -> EventBody {
    drafted("D-1", draft_no, &[option("A", a), option("B", b)])
}

fn fundamental(id: &str) -> EventBody {
    EventBody::DecisionMarkedFundamental(marked(id, "x", Person::Driver))
}

fn irreversible(id: &str) -> EventBody {
    EventBody::DecisionMarkedIrreversible(marked(id, "x", Person::Driver))
}

/// D-1 waits for T-9, which is there.
fn hold(state: &mut State) {
    let until = TaskId(9);
    fold_in(state, common::add_task(9, Priority::P2));
    fold_in(state, deferred("D-1", until));
    fold_in(
        state,
        EventBody::DecisionHeld(DecisionHeld {
            decision_id: "D-1".into(),
            until,
            cause: HoldCause::Deferred,
        }),
    );
}

fn deferred(id: &str, until: TaskId) -> EventBody {
    EventBody::DecisionDeferred(DecisionDeferred {
        decision_id: id.into(),
        until,
        by: Person::Driver,
    })
}

fn d1(state: &State) -> &Decision {
    &state.decisions[&"D-1".into()]
}

/// Every way to a default there is, out of 2,268 decisions: the grade of the
/// recommended option, a class on it or on the other one, the word of the judge, a
/// mark, a hold and a newer draft that was ordered.
#[test]
fn only_three_ways_lead_to_a_default() {
    use Agreement::{Agree, Disagree, Failed, Unsure};
    let words_of_a_judge = || {
        let ratings = [
            None,
            Some(Rating::Easy),
            Some(Rating::Moderate),
            Some(Rating::Fundamental),
            Some(Rating::Irreversible),
        ];
        let verdicts = [Agree, Disagree, Unsure, Failed];
        let said = verdicts.map(|verdict| ratings.map(|rated| Some((verdict, rated))));
        [None].into_iter().chain(said.into_iter().flatten())
    };
    let mut applied = Vec::new();
    let mut asked = 0;
    for grade in ["easy", "moderate", "fundamental"] {
        for class_on in [None, Some("A"), Some("B")] {
            for said in words_of_a_judge() {
                for mark in [None, Some(fundamental("D-1")), Some(irreversible("D-1"))] {
                    for (is_held, is_redrafted) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        let mut options = [option("A", grade), option("B", "easy")];
                        for option in &mut options {
                            if class_on.is_some_and(|id| option["id"] == id) {
                                option["irreversible_class"] = json!("paid");
                            }
                        }
                        let mut state = after(&[drafted("D-1", 1, &options)]);
                        if let Some((verdict, rated)) = said {
                            fold_in(&mut state, judged(1, "D-1", 1, verdict, rated));
                        }
                        if let Some(mark) = &mark {
                            fold_in(&mut state, mark.clone());
                        }
                        if is_redrafted {
                            fold_in(&mut state, redraft("D-1"));
                        }
                        if is_held {
                            hold(&mut state);
                        }

                        let defaults = defaults(&state);

                        asked += 1;
                        if !defaults.is_empty() {
                            let judgment = (grade != "easy").then_some(1);
                            assert_eq!(defaults, default_of(1, "A", judgment));
                            let case = (grade, class_on, said, mark.clone(), is_held, is_redrafted);
                            applied.push(case);
                        }
                    }
                }
            }
        }
    }
    let plain = |grade, said| (grade, None, said, None, false, false);
    assert_eq!(
        applied,
        [
            plain("easy", None),
            plain("moderate", Some((Agree, Some(Rating::Easy)))),
            plain("moderate", Some((Agree, Some(Rating::Moderate)))),
        ]
    );
    assert_eq!(asked, 3 * 3 * 21 * 3 * 4);
}

/// Each class makes the decision the user's, on whatever option it is. A grade of
/// `fundamental` does so only on the option that a draft recommends (F2-J18).
#[test]
fn no_class_ever_applies_by_itself() {
    for class in [
        "outward",
        "paid",
        "user-data",
        "security-model",
        "credentials",
    ] {
        for (a, b) in [
            (option_of_class("A", "easy", class), option("B", "easy")),
            (option("A", "easy"), option_of_class("B", "easy", class)),
        ] {
            let state = after(&[drafted("D-1", 1, &[a, b])]);
            assert_eq!(defaults(&state), [], "{class}");
            assert_eq!(d1(&state).whose(), Whose::User, "{class}");
        }
    }
    let beside = after(&[draft_of(1, "easy", "fundamental")]);
    assert_eq!(defaults(&beside), default_of(1, "A", None));
}

/// What an earlier draft said of the decision counts, and an earlier verdict counts
/// for nothing but its own draft.
#[test]
fn a_new_draft_defaults_only_when_no_other_draft_is_in_the_way() {
    use Agreement::{Agree, Disagree};
    let moderate = Some(Rating::Moderate);
    let table = [
        (
            "a class on an option of the first draft",
            vec![
                drafted(
                    "D-1",
                    1,
                    &[
                        option("A", "fundamental"),
                        option_of_class("B", "easy", "paid"),
                    ],
                ),
                draft_of(2, "easy", "easy"),
            ],
            vec![],
        ),
        (
            "the first draft recommended a fundamental option",
            vec![
                draft_of(1, "fundamental", "easy"),
                drafted("D-1", 2, &[option("B", "easy"), option("C", "easy")]),
            ],
            vec![],
        ),
        (
            "the option was fundamental in a draft that did not recommend it",
            vec![
                drafted(
                    "D-1",
                    1,
                    &[option("B", "moderate"), option("A", "fundamental")],
                ),
                judged(1, "D-1", 1, Disagree, moderate),
                draft_of(2, "easy", "easy"),
            ],
            vec![],
        ),
        (
            "the judge of the first draft is at work",
            vec![draft_of(1, "moderate", "easy"), draft_of(2, "easy", "easy")],
            vec![],
        ),
        (
            "the judge of the first draft has ended",
            vec![
                draft_of(1, "moderate", "easy"),
                draft_of(2, "easy", "easy"),
                judged(1, "D-1", 1, Disagree, moderate),
            ],
            default_of(2, "A", None),
        ),
        (
            "only the first draft has the word of its judge",
            vec![
                draft_of(1, "moderate", "easy"),
                draft_of(2, "moderate", "easy"),
                judged(1, "D-1", 1, Agree, moderate),
            ],
            vec![],
        ),
        (
            "the judges disagree about the two drafts",
            vec![
                draft_of(1, "moderate", "easy"),
                draft_of(2, "moderate", "easy"),
                judged(1, "D-1", 1, Agree, moderate),
                judged(2, "D-1", 2, Disagree, moderate),
            ],
            vec![],
        ),
        (
            "the judge agrees with the newest",
            vec![
                draft_of(1, "moderate", "easy"),
                draft_of(2, "moderate", "easy"),
                judged(1, "D-1", 1, Disagree, moderate),
                judged(2, "D-1", 2, Agree, moderate),
            ],
            default_of(2, "A", Some(2)),
        ),
        (
            "the older draft came last",
            vec![draft_of(2, "easy", "easy"), draft_of(1, "easy", "moderate")],
            default_of(2, "A", None),
        ),
    ];
    for (name, drafts, expected) in table {
        let events = [vec![redraft("D-1")], drafts].concat();
        let state = after(&events);
        assert_eq!(defaults(&state), expected, "{name}");
    }
}

#[test]
fn a_decision_that_a_person_or_another_one_ended_does_not_default() {
    for ends in [
        answered("D-1", 1, "B", Person::User),
        answered("D-1", 1, "B", Person::Driver),
        withdrawn("D-1"),
        superseded("D-1", "D-2"),
        closed("D-1", ClosedAs::OriginalDropped),
    ] {
        let mut state = after(&[raised("D-2"), draft_of(1, "easy", "easy")]);
        assert_eq!(defaults(&state), default_of(1, "A", None));
        fold_in(&mut state, ends.clone());
        assert_eq!(defaults(&state), [], "{ends:?}");
    }
}

/// The gate reads the record of the verdict itself, and what it does not find or
/// does not know is no reason for a default.
#[test]
fn a_record_that_is_missing_or_names_another_draft_gives_no_default() {
    let agreed = || {
        after(&[
            draft_of(1, "moderate", "easy"),
            judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Moderate)),
        ])
    };
    let subject = |id: &str, draft_no| DraftSubject {
        decision_id: id.into(),
        draft_no,
    };
    let judgment = |judged: Judged| JudgmentRecorded {
        judgment_id: JudgmentId(1),
        job_id: JobId(30),
        judged,
    };
    let of = |subject| {
        judgment(Judged::DecisionDefault {
            subject,
            verdict: Agreement::Agree,
            rated: Some(Rating::Moderate),
            irreversible_options: [].into(),
            evidence: bounded(vec![]),
            reason: words("x"),
        })
    };
    let posted = judgment(Judged::DecisionDraft {
        subject: subject("D-1", 1),
        verdict: Rating::Easy,
        reason: words("x"),
    });
    assert_eq!(defaults(&agreed()), default_of(1, "A", Some(1)));

    let mut state = agreed();
    state.judgments.clear();
    assert_eq!(defaults(&state), []);
    for other in [of(subject("D-1", 2)), of(subject("D-2", 1)), posted] {
        let mut state = agreed();
        state.judgments.insert(JudgmentId(1), other.clone());
        assert_eq!(defaults(&state), [], "{other:?}");
    }
    let mut same = agreed();
    same.judgments.insert(JudgmentId(1), of(subject("D-1", 1)));
    assert_eq!(defaults(&same), default_of(1, "A", Some(1)));
    let mut about_b = of(subject("D-1", 1));
    if let Judged::DecisionDefault {
        irreversible_options,
        ..
    } = &mut about_b.judged
    {
        irreversible_options.insert("B".into());
    }
    same.judgments.insert(JudgmentId(1), about_b);
    assert_eq!(defaults(&same), []);

    let entry = draft_of(1, "easy", "easy").to_envelope().payload["entry"].clone();
    let unknown = with(entry, "/recommended", json!("C"));
    let state = after(&[EventBody::DecisionPosted(DecisionPosted {
        decision_id: "D-1".into(),
        draft_no: 1,
        job_id: JobId(20),
        entry: serde_json::from_value(unknown).unwrap(),
    })]);
    assert_eq!(defaults(&state), []);
}

/// F2-J95: the core cannot know how such a default is taken back.
#[test]
fn a_draft_without_an_undo_plan_does_not_default() {
    let without_a_plan = |grade: &str| {
        let entry = draft_of(1, grade, "easy").to_envelope().payload["entry"].clone();
        EventBody::DecisionPosted(DecisionPosted {
            decision_id: "D-1".into(),
            draft_no: 1,
            job_id: JobId(20),
            entry: serde_json::from_value(with(entry, "/undo_plan", Value::Null)).unwrap(),
        })
    };
    let agreed = judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Moderate));

    let easy = after(&[without_a_plan("easy")]);
    let moderate = after(&[without_a_plan("moderate"), agreed]);

    assert_eq!(defaults(&easy), []);
    assert_eq!(defaults(&moderate), []);
}

/// F2-J97: the judge can find it on an option that the draft does not recommend.
#[test]
fn an_option_that_the_judge_finds_irreversible_gives_the_decision_to_the_user() {
    let state = after(&[
        draft_of(1, "moderate", "easy"),
        judged_irreversible(1, "D-1", 1, &["B"]),
    ]);

    assert_eq!(defaults(&state), []);
    assert_eq!(d1(&state).whose(), Whose::User);
    let by = MarkedBy::Judge {
        draft_no: 1,
        judgment_id: JudgmentId(1),
    };
    let reason = "read the store".into();
    assert_eq!(d1(&state).irreversible, Some(Mark { by, reason }));
    assert_eq!(d1(&state).fundamental, None);
}

/// F2-J93. Everything else of the pass is as it was.
#[test]
fn the_switch_holds_every_default() {
    let posted = |grade| {
        let mut state = Sim::ready_with(config_with_complex(None)).state;
        fold_in(&mut state, raised("D-1"));
        (state, draft_of(1, grade, "easy"))
    };
    let (easy, draft) = posted("easy");
    let (mut open, mut held, mut by_the_core) = (easy.clone(), easy.clone(), easy);

    let with_defaults = step_with(&mut open, &draft, true).unwrap();
    let without = step_with(&mut held, &draft, false).unwrap();
    let decided = step(&mut by_the_core, &draft).unwrap();

    assert!(names(&with_defaults).contains(&"decision.defaulted"));
    assert!(!names(&without).contains(&"decision.defaulted"));
    assert_eq!(d1(&held).state, DecisionState::Open);
    assert_eq!(decide_with(&held, false), Ok(vec![]));
    assert_eq!(
        decide_with(&held, true).unwrap()[..1],
        default_of(1, "A", None)
    );
    let expected = [without, with_defaults][usize::from(knobs::DEFAULTS_APPLY)].clone();
    assert_eq!(decided, expected);
    let expected = decide_with(&held, knobs::DEFAULTS_APPLY);
    assert_eq!(decide(&held), expected);

    let (mut moderate, draft) = posted("moderate");
    let judged = step_with(&mut moderate, &draft, false).unwrap();
    assert!(names(&judged).contains(&"job.created"));
}

/// Flow 2 §8.1: an unrated decision whose row ended creates no rows.
#[test]
fn a_redesign_defaults_only_while_its_row_is_there() {
    let with_row = |source, state: Option<TaskState>| {
        let mut sim = Sim::ready();
        if let Some(state) = state {
            fold_in(
                &mut sim.state,
                EventBody::TaskCreated(task(1, Priority::P2)),
            );
            sim.state.tasks.get_mut(&TaskId(1)).unwrap().state = state;
        }
        let asked = DecisionRaised {
            source,
            ..question("D-1")
        };
        fold_in(&mut sim.state, EventBody::DecisionRaised(asked));
        fold_in(&mut sim.state, draft_of(1, "easy", "easy"));
        defaults(&sim.state)
    };
    let dropped = || TaskState::Dropped {
        reason: DropReason::User,
    };
    let applies = default_of(1, "A", None);
    let redesign = |state| with_row(DecisionSource::Redesign, state);
    let blocked = TaskState::Blocked {
        reason: BlockedReason::RelaunchCap,
    };

    assert_eq!(redesign(Some(blocked)), applies);
    assert_eq!(redesign(Some(TaskState::Done { finished_by: None })), []);
    assert_eq!(redesign(Some(dropped())), []);
    assert_eq!(redesign(None), []);
    let of_a_result = with_row(DecisionSource::Result, Some(dropped()));
    assert_eq!(of_a_result, applies);
}

/// Until flow 2 §7 is built, only the option in force can apply again.
#[test]
fn a_default_replaces_no_ruling() {
    let steered = |ruling: &str| {
        let mut state = after(&[draft_of(1, "easy", "easy"), defaulted("D-1", 1, ruling)]);
        fold_in(&mut state, redraft("D-1"));
        let decision = state.decisions.get_mut(&"D-1".into()).unwrap();
        decision.state = DecisionState::Open;
        decision.drafts_ordered = 2;
        fold_in(&mut state, draft_of(2, "easy", "easy"));
        defaults(&state)
    };

    assert_eq!(steered("B"), []);
    assert_eq!(steered("A"), default_of(2, "A", None));
}

/// The rows of the option come in the batch behind it, in the pass of the draft.
#[test]
fn a_default_is_carried_out_directly_after_it() {
    let mut state = Sim::ready().state;
    fold_in(&mut state, raised("D-1"));
    let rows = [entry_row("r1", &[]), entry_row("r2", &["r1"])];
    let options = [option_with_rows("A", &rows), option("B", "easy")];

    let decisions = step_with_defaults(&mut state, &drafted("D-1", 1, &options)).unwrap();

    let first = decisions
        .iter()
        .position(|decision| decision.type_name() == "decision.defaulted");
    assert_eq!(
        names(&decisions)[first.unwrap()..][..4],
        [
            "decision.defaulted",
            "task.created",
            "task.created",
            "decision.carried"
        ]
    );
    assert_eq!(d1(&state).state, DecisionState::Defaulted);
    assert_eq!(decide_with_defaults(&state).unwrap(), []);
}

/// An answer and a pass that could follow the recommendation, in both orders: what
/// is first stands.
#[test]
fn an_answer_and_a_default_never_both_apply() {
    let ready = after(&[draft_of(1, "easy", "easy")]);
    let ruling = |state: &State| {
        let ruling = d1(state).in_force().unwrap();
        (
            ruling.option_id.0.clone(),
            ruling.ruling_no,
            d1(state).state.clone(),
        )
    };
    let tick = |state: &State| common::tick(state.tick_no + 1, state.now, TickTrigger::Periodic);

    let mut answer_first = ready.clone();
    let decisions =
        step_with_defaults(&mut answer_first, &answered("D-1", 1, "B", Person::User)).unwrap();
    assert!(!names(&decisions).contains(&"decision.defaulted"));
    let ticked = tick(&answer_first);
    assert_eq!(step_with_defaults(&mut answer_first, &ticked).unwrap(), []);
    let closed = DecisionState::Answered { no_option: None };
    assert_eq!(ruling(&answer_first), ("B".into(), 1, closed.clone()));

    let mut tick_first = ready.clone();
    step_with_defaults(&mut tick_first, &tick(&ready)).unwrap();
    assert_eq!(
        ruling(&tick_first),
        ("A".into(), 1, DecisionState::Defaulted)
    );
    let decisions =
        step_with_defaults(&mut tick_first, &answered("D-1", 1, "A", Person::User)).unwrap();
    assert_eq!(decisions, []);
    assert_eq!(ruling(&tick_first), ("A".into(), 1, closed));
}

// ---------- a default that is too large for a pass ----------

/// A core with D-1, on a board where an option with `rows` moves its deps `chain`
/// times each.
fn on_chains(chain: u64) -> (Sim, Vec<Value>) {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(raised("D-1"));
    let rows = rows_on_chains(&mut sim, chain);
    (sim, rows)
}

fn entry_with(grade: &str, rows: &[Value]) -> Value {
    json!({"entry": entry_of(&[full_option("A", grade, rows), full_option("B", "easy", &[])])})
}

fn large(id: &str, rows: &[Value]) -> EventBody {
    let options = [
        full_option("A", "easy", rows),
        full_option("B", "easy", &[]),
    ];
    drafted(id, 1, &options)
}

/// The decisions whose default was too large.
fn told(state: &State) -> Vec<String> {
    let alerts = state.alerts.iter();
    let too_large = alerts.filter(|alert| alert.kind == AlertKind::DecisionDefaultTooLarge);
    let ids = too_large.filter_map(|alert| {
        let Subject::Decision { decision_id } = &alert.subject else {
            return None;
        };
        Some(decision_id.to_string())
    });
    ids.collect()
}

/// Nobody but a person goes on with D-1, and is told so once. The rest of the pass
/// stands.
fn assert_left_open(sim: &mut Sim, decisions: &[EventBody]) {
    let count = |name| names(decisions).iter().filter(|n| **n == name).count();
    assert_eq!(count("decision.defaulted"), 0);
    assert_eq!(count("task.created"), 0);
    assert_eq!(count("task.dep_changed"), 0);
    assert_eq!(d1(&sim.state).state, DecisionState::Open);
    assert_eq!(d1(&sim.state).ruling, None);
    let detail = "draft 1 recommends option A, and the core did not follow it by itself: with the \
                  tasks of that option it had to decide more than 10000 things at once, the last \
                  one a `task.dep_changed`. D-1 is the driver's decision. To answer it, run `core decision answer D-1 --draft 1 --option \
                  <option>`. An answer with option A can be refused for the same reason, and then \
                  another option is the way on";
    let subject = Subject::Decision {
        decision_id: "D-1".into(),
    };
    let told = common::alert(AlertKind::DecisionDefaultTooLarge, subject, detail);
    assert_eq!(decisions.iter().filter(|d| **d == told).count(), 1);

    assert_eq!(decide_with_defaults(&sim.state).unwrap(), []);
    let later = sim.wait(Span::hours(3));
    assert!(!names(&later).contains(&"decision.defaulted"));
    assert!(!later.contains(&told));
    assert_eq!(d1(&sim.state).state, DecisionState::Open);
}

/// F2-J94: the result whose pass has the default too large is recorded, and its job
/// ends well.
fn assert_no_result_is_lost(sim: &mut Sim, decisions: &[EventBody]) {
    assert_eq!(names(decisions)[0], "result.applied");
    let ended = names(decisions).contains(&"job.finished");
    assert!(ended, "{:?}", names(decisions));
    assert_left_open(sim, decisions);
    let mut jobs = sim.state.jobs.values();
    assert!(jobs.all(|job| job.state == JobState::Succeeded));
}

#[test]
fn a_default_that_a_pass_cannot_hold_loses_no_draft() {
    let (mut sim, rows) = on_chains(50);

    let decisions = draft(&mut sim, "D-1", 1, &entry_with("easy", &rows));

    assert_no_result_is_lost(&mut sim, &decisions);
    // The way out that the alert names.
    let answer = answered("D-1", 1, "A", Person::Driver);
    assert!(step_with_defaults(&mut sim.state.clone(), &answer).is_err());
    let decisions = sim.input(answered("D-1", 1, "B", Person::Driver));
    assert!(names(&decisions).contains(&"alert.cleared"));
    assert_eq!(told(&sim.state), Vec::<String>::new());
}

#[test]
fn a_default_that_a_pass_cannot_hold_loses_no_verdict() {
    let (mut sim, rows) = on_chains(50);
    draft(&mut sim, "D-1", 1, &entry_with("moderate", &rows));

    let decisions = judge_draft(&mut sim, "D-1", 1, &verdict("agree", "moderate"));

    assert_no_result_is_lost(&mut sim, &decisions);
}

/// J131: a tick that does not settle ends the core, and the tick after its start
/// would end it again.
#[test]
fn a_default_that_a_pass_cannot_hold_ends_no_tick() {
    let (mut sim, rows) = on_chains(50);
    fold_in(&mut sim.state, large("D-1", &rows));

    let decisions = sim.tick();

    assert_left_open(&mut sim, &decisions);
}

#[test]
fn a_default_that_a_pass_cannot_hold_ends_no_boot() {
    let (mut sim, rows) = on_chains(50);
    fold_in(&mut sim.state, large("D-1", &rows));

    let decisions = sim.boot(config_with_complex(None));

    assert_left_open(&mut sim, &decisions);
}

#[test]
fn the_largest_default_that_a_pass_can_hold_applies() {
    let (mut sim, rows) = on_chains(49);
    let decisions = draft(&mut sim, "D-1", 1, &entry_with("easy", &rows));
    let count = |name| names(&decisions).iter().filter(|n| **n == name).count();
    assert_eq!(d1(&sim.state).state, DecisionState::Defaulted);
    assert_eq!(
        (count("task.created"), count("task.dep_changed")),
        (20, 9_800)
    );
}

/// The next default waits until the rows of the last one are there and their deps have
/// moved. Without that, each large one doubles the work of the pass.
#[test]
fn defaults_apply_one_after_another() {
    let (mut sim, rows) = on_chains(1);
    fold_in(&mut sim.state, raised("D-2"));
    for id in ["D-1", "D-2"] {
        fold_in(&mut sim.state, large(id, &rows[..1]));
    }

    let decisions = sim.tick();

    let one = [
        "decision.defaulted",
        "task.created",
        "decision.carried",
        "task.dep_changed",
    ];
    let mut order = names(&decisions);
    order.retain(|name| one.contains(name));
    order.dedup();
    assert_eq!(order, [one, one].concat());
}

#[test]
fn a_small_default_applies_beside_one_that_is_too_large() {
    let (mut sim, rows) = on_chains(50);
    for id in ["D-0", "D-2"] {
        fold_in(&mut sim.state, raised(id));
        let small = [
            option_with_rows("A", &[entry_row("r1", &[])]),
            option("B", "easy"),
        ];
        fold_in(&mut sim.state, drafted(id, 1, &small));
    }
    fold_in(&mut sim.state, large("D-1", &rows));
    let decisions = sim.tick();
    let carried = decisions.iter().filter_map(|decision| {
        let EventBody::DecisionCarried(carried) = decision else {
            return None;
        };
        Some(carried.decision_id.0.as_str())
    });
    assert_eq!(carried.collect::<Vec<_>>(), ["D-0", "D-2"]);
    assert_eq!(d1(&sim.state).state, DecisionState::Open);
    assert_eq!(told(&sim.state), ["D-1"]);
}

/// The wide one fits, and leaves too little room for all the others. Each of them
/// either applies or is told of, and the wide one stands.
#[test]
fn sixty_small_defaults_settle_beside_a_wide_one() {
    let (mut sim, rows) = on_chains(49);
    fold_in(&mut sim.state, large("D-1", &rows));
    let small: Vec<String> = (100..160).map(|n| format!("D-{n}")).collect();
    for id in &small {
        fold_in(&mut sim.state, raised(id));
        let options = [
            option_with_rows("A", &[entry_row("r1", &[])]),
            option("B", "easy"),
        ];
        fold_in(&mut sim.state, drafted(id, 1, &options));
    }

    let decisions = sim.tick();

    assert_eq!(d1(&sim.state).state, DecisionState::Defaulted);
    let told: BTreeSet<String> = told(&sim.state).into_iter().collect();
    assert!(decisions.len() <= 10_000 + told.len());
    let is_open = |id: &&String| {
        let decision = &sim.state.decisions[&DecisionId::from(id.as_str())];
        decision.state == DecisionState::Open
    };
    let open: Vec<&String> = small.iter().filter(is_open).collect();
    assert!(told.iter().eq(open), "{told:?}");
    assert!((1..60).contains(&told.len()), "{}", told.len());
}

/// Each fits by itself, and both do not. The first one keeps its rows.
#[test]
fn of_two_large_defaults_the_first_applies() {
    let (mut sim, rows) = on_chains(49);
    fold_in(&mut sim.state, raised("D-2"));
    fold_in(&mut sim.state, large("D-2", &rows));

    let decisions = step_with_defaults(&mut sim.state, &large("D-1", &rows)).unwrap();

    assert!(decisions.len() <= 10_000);
    let states = ["D-1", "D-2"].map(|id| sim.state.decisions[&id.into()].state.clone());
    assert_eq!(states, [DecisionState::Defaulted, DecisionState::Open]);
    assert_eq!(told(&sim.state), ["D-2"]);
}

/// The alert is on the default. It ends when nothing would apply any more, and a
/// new draft is tried again.
#[test]
fn a_new_draft_is_tried_again_after_one_that_was_too_large() {
    let (mut sim, rows) = on_chains(50);
    draft(&mut sim, "D-1", 1, &entry_with("easy", &rows));
    assert_eq!(told(&sim.state), ["D-1"]);
    for ends in [fundamental("D-1"), withdrawn("D-1")] {
        let mut state = sim.state.clone();
        step_with_defaults(&mut state, &ends).unwrap();
        assert_eq!(told(&state), Vec::<String>::new());
    }

    sim.input(redraft("D-1"));
    assert_eq!(told(&sim.state), Vec::<String>::new());
    draft(&mut sim, "D-1", 2, &entry_with("easy", &[]));
    assert_eq!(d1(&sim.state).state, DecisionState::Defaulted);
}

// ---------- a second model beside the gate ----------

/// What the log says of one decision, by the words of flow 2 §5 and not by those
/// of the code.
#[derive(Debug, Default)]
struct Seen {
    ordered: u32,
    entries: BTreeMap<u32, Value>,
    verdicts: BTreeMap<u32, (JudgmentId, String, Option<String>)>,
    /// A judge found an option that no later work can undo.
    has_irreversible: bool,
    /// What stands in the way whatever the drafts say: a mark, a hold, the end of
    /// the decision, and the end of the row that a redesign replaces.
    in_the_way: BTreeSet<&'static str>,
}

impl Seen {
    fn see(&mut self, body: &EventBody) {
        let stored = body.to_envelope();
        let payload = &stored.payload;
        let draft_no = || u32::try_from(payload["draft_no"].as_u64().unwrap()).unwrap();
        match body.type_name() {
            "decision.raised" => self.ordered = 1,
            "decision.redraft_requested" => self.ordered += 1,
            "decision.posted" => {
                self.entries.insert(draft_no(), payload["entry"].clone());
            }
            "decision.marked_fundamental" | "decision.marked_irreversible" => {
                self.in_the_way.insert("mark");
            }
            "decision.defaulted" | "decision.answered" | "decision.withdrawn"
            | "decision.closed" => {
                self.in_the_way.insert("end");
            }
            "decision.held" => {
                self.in_the_way.insert("hold");
            }
            "decision.released" => {
                self.in_the_way.remove("hold");
                // The task did its work, and a new draft is made from that.
                self.ordered += u32::from(payload["outcome"] == "done");
            }
            "decision.carried" | "decision.deferred" => {}
            other => panic!("the model does not know {other}"),
        }
    }

    fn judge(&mut self, judgment: &JudgmentRecorded) {
        if let Judged::DecisionDefault {
            subject,
            verdict,
            rated,
            irreversible_options,
            ..
        } = &judgment.judged
        {
            self.has_irreversible |= !irreversible_options.is_empty();
            let word = |value: Value| value.as_str().map(str::to_owned);
            let said = word(json!(verdict)).unwrap();
            let verdict = (judgment.judgment_id, said, word(json!(rated)));
            self.verdicts.insert(subject.draft_no, verdict);
        }
    }

    /// Whether the id of an option is all that stands in the way of a default.
    fn waits_for_an_id(&mut self) -> bool {
        let has_one = std::mem::take(&mut self.has_irreversible);
        let is_allowed = self.allowed().is_some();
        self.has_irreversible = has_one;
        has_one && is_allowed
    }

    /// The draft, the option and the judgment of the default that the flow allows.
    fn allowed(&self) -> Option<(u32, String, Option<JudgmentId>)> {
        if !self.in_the_way.is_empty() || self.has_irreversible {
            return None;
        }
        let newest = self.entries.get(&self.ordered)?;
        let recommended = |entry: &Value| {
            let options = entry["options"].as_array().unwrap().iter();
            let mut options = options.filter(|option| option["id"] == entry["recommended"]);
            options.next().unwrap().clone()
        };
        let mut was_fundamental = BTreeSet::new();
        for (draft_no, entry) in &self.entries {
            for option in entry["options"].as_array().unwrap() {
                if !option["irreversible_class"].is_null() {
                    return None;
                }
                if option["reversibility"] == "fundamental" {
                    was_fundamental.insert(option["id"].to_string());
                }
            }
            let chosen = recommended(entry);
            if was_fundamental.contains(&chosen["id"].to_string()) {
                return None;
            }
            let needs_a_judge = chosen["reversibility"] == "moderate";
            let rated = self.verdicts.get(draft_no).map(|(_, _, rated)| rated);
            let is_the_users = matches!(
                rated,
                Some(Some(rated)) if ["fundamental", "irreversible"].contains(&rated.as_str())
            );
            if is_the_users || (needs_a_judge && rated.is_none()) {
                return None;
            }
        }
        let chosen = recommended(newest);
        let id = chosen["id"].as_str().unwrap().to_owned();
        if chosen["reversibility"] == "easy" {
            return Some((self.ordered, id, None));
        }
        let (judgment, verdict, _) = &self.verdicts[&self.ordered];
        (verdict == "agree").then_some((self.ordered, id, Some(*judgment)))
    }
}

/// The decision that an event is about.
fn decision_of(body: &EventBody) -> Option<String> {
    let payload = body.to_envelope().payload;
    let is_of_one = body.type_name().starts_with("decision.");
    let id = payload["decision_id"].as_str()?;
    is_of_one.then(|| id.to_owned())
}

struct Walk {
    sim: Sim,
    dice: Dice,
    seen: BTreeMap<String, Seen>,
    /// The defaults that needed no judge, and those that did.
    applied: [u32; 2],
    waited_for_an_id: BTreeSet<String>,
    held: u32,
}

impl Walk {
    fn of(dice: Dice) -> Self {
        let mut sim = Sim::ready_with(config_with_complex(None));
        let mut seen = BTreeMap::new();
        for n in 1..=3 {
            sim.input(EventBody::TaskCreated(TaskCreated {
                needs: vec!["D-9".into()],
                ..task(n, Priority::P2)
            }));
        }
        for n in 1..=4 {
            let id = format!("D-{n}");
            let source = if n % 2 == 0 {
                DecisionSource::Redesign
            } else {
                DecisionSource::Result
            };
            let task_id = TaskId(n.min(3));
            let raised = EventBody::DecisionRaised(DecisionRaised {
                source,
                subject: Some(DecisionSubject::Task { task_id }),
                ..question(&id)
            });
            sim.input(raised.clone());
            let mut of_it = Seen::default();
            of_it.see(&raised);
            seen.insert(id, of_it);
        }
        Self {
            sim,
            dice,
            seen,
            applied: [0, 0],
            waited_for_an_id: BTreeSet::new(),
            held: 0,
        }
    }

    fn pick<'t>(&mut self, from: &[&'t str]) -> &'t str {
        from[usize::try_from(self.dice.below(from.len() as u64)).unwrap()]
    }

    /// A draft of two options out of three, in some order.
    fn entry(&mut self) -> Value {
        let grades = [
            "easy",
            "easy",
            "moderate",
            "moderate",
            "moderate",
            "fundamental",
        ];
        let first = self.pick(&["A", "B"]);
        let second = self.pick(&["C", if first == "A" { "B" } else { "A" }]);
        let mut options = [first, second].map(|id| {
            let grade = self.pick(&grades);
            full_option(id, grade, &[row_of("r1", &[])])
        });
        if self.dice.below(12) == 0 {
            options[1]["irreversible_class"] = json!("outward");
        }
        json!({"entry": entry_of(&options)})
    }

    /// Records an input, and holds each default of the pass to the model.
    fn input(&mut self, body: EventBody) {
        let decisions = self.sim.input(body.clone());
        for body in [body].iter().chain(&decisions) {
            if let EventBody::JudgmentRecorded(judgment) = body
                && let Judged::DecisionDefault { subject, .. } = &judgment.judged
            {
                let of_it = self.seen.get_mut(&subject.decision_id.0).unwrap();
                of_it.judge(judgment);
            }
            if let EventBody::TaskDropRequested(drop) = body {
                for (id, of_it) in &mut self.seen {
                    let asked = &self.sim.state.decisions[&DecisionId::from(id.as_str())].asked;
                    let is_about_it = asked.source == DecisionSource::Redesign
                        && asked.subject
                            == Some(DecisionSubject::Task {
                                task_id: drop.task_id,
                            });
                    if is_about_it {
                        of_it.in_the_way.insert("no row");
                    }
                }
            }
            let Some(id) = decision_of(body) else {
                continue;
            };
            let of_it = self.seen.get_mut(&id).unwrap();
            if let EventBody::DecisionDefaulted(default) = body {
                let applied = (
                    default.draft_no,
                    default.option_id.0.clone(),
                    default.judgment_id,
                );
                assert_eq!(of_it.allowed(), Some(applied), "{id} {of_it:?}");
                self.applied[usize::from(default.judgment_id.is_some())] += 1;
            }
            of_it.see(body);
        }
        for (id, of_it) in &mut self.seen {
            assert_eq!(
                of_it.allowed(),
                None,
                "{id} defaults in the pass that allows it"
            );
            if of_it.waits_for_an_id() {
                self.waited_for_an_id.insert(id.clone());
            }
        }
    }

    /// The drafters and the judges that run or can run, with their attempt.
    fn runs(&mut self) -> Vec<(AttemptRef, bool)> {
        let jobs = self.sim.state.jobs.values();
        let runs = jobs.filter_map(|job| {
            let state::Owner::Own { job: taskless, .. } = &job.owner else {
                return None;
            };
            let attempt = job.attempts.last().filter(|a| a.state.is_live())?;
            let at = common::at(job.job_id.0, attempt.no);
            Some((at, taskless.work.judged_draft().is_some()))
        });
        runs.collect()
    }

    fn step(&mut self) {
        let id = self.pick(&["D-1", "D-2", "D-3", "D-4"]);
        let state = self.sim.state.decisions[&id.into()].clone();
        let newest = state.newest_draft().map(|(draft_no, _)| draft_no);
        match self.dice.below(24) {
            0..=13 => {
                let runs = self.runs();
                if runs.is_empty() {
                    return;
                }
                let which = usize::try_from(self.dice.below(runs.len() as u64)).unwrap();
                let (at, is_judge) = runs[which];
                if self.sim.attempt_state(at) == state::AttemptState::Assigned {
                    self.sim.start(at);
                }
                if self.dice.below(12) == 0 {
                    self.input(common::death(at, Cause::InvalidResult));
                } else if is_judge {
                    let said = self.pick(&["agree", "agree", "agree", "disagree", "unsure"]);
                    let ratings = [
                        "easy",
                        "moderate",
                        "moderate",
                        "fundamental",
                        "irreversible",
                    ];
                    let rated = self.pick(&ratings);
                    let mut word = verdict(said, rated);
                    if self.dice.below(5) == 0 {
                        let job = &self.sim.state.jobs[&at.job_id];
                        word["irreversible_options"] = json!([an_option_of(&self.sim.state, job)]);
                    }
                    self.input(judge_result(at, &word));
                } else {
                    let entry = self.entry();
                    self.input(drafter_result(at, &entry));
                }
            }
            14..=16
                if state.state == DecisionState::Open || state.state == DecisionState::Raised =>
            {
                self.input(redraft(id));
            }
            17 => self.input(fundamental(id)),
            18 if newest.is_some() && state.ruling.is_none() && !state.is_closed() => {
                self.input(answered(
                    id,
                    newest.unwrap(),
                    state_option(&state),
                    Person::User,
                ));
            }
            19 if state.ruling.is_none() && !state.is_closed() => self.input(withdrawn(id)),
            20 if self.dice.below(3) == 0 => {
                let task_id = TaskId(1 + self.dice.below(3));
                let reason = "not needed".into();
                self.input(EventBody::TaskDropRequested(TaskDropRequested {
                    task_id,
                    reason,
                }));
            }
            21 | 22 => self.turn_the_hold(id),
            _ => {
                let state = &self.sim.state;
                let tick = common::tick(state.tick_no + 1, state.now, TickTrigger::Periodic);
                self.input(tick);
            }
        }
    }

    /// Puts a decision off until a new task ends, or ends the one that it waits for.
    fn turn_the_hold(&mut self, id: &str) {
        let state = &self.sim.state;
        if let DecisionState::Held { until } = state.decisions[&id.into()].state {
            let to = if self.dice.below(2) == 0 {
                TaskState::Done { finished_by: None }
            } else {
                TaskState::Dropped {
                    reason: DropReason::User,
                }
            };
            let from = state.tasks[&until].state.clone();
            self.input(common::changed(until.0, from, to, TransitionCause::Hold));
            return;
        }
        let until = state.next_task_id();
        let defer = deferred(id, until);
        let decision = &state.decisions[&id.into()];
        if decision.state == DecisionState::Open && decision.ruling.is_none() {
            self.input(EventBody::TaskCreated(TaskCreated {
                needs: vec!["D-9".into()],
                ..task(until.0, Priority::P2)
            }));
            assert_eq!(self.sim.state.admit(&defer), Ok(()));
            self.input(defer);
            self.held += 1;
        }
    }
}

/// The last option of the draft that the job judges.
fn an_option_of(state: &State, job: &state::Job) -> String {
    let state::Owner::Own { job: taskless, .. } = &job.owner else {
        panic!("a judge has no task");
    };
    let draft = taskless.work.judged_draft().unwrap();
    let entry = &state.decisions[&draft.decision_id].drafts[&draft.draft_no].entry;
    entry.options.last().unwrap().id.to_string()
}

/// An option of the newest draft.
fn state_option(decision: &Decision) -> &str {
    let (_, entry) = decision.newest_draft().unwrap();
    &entry.options[0].id.0
}

/// No default without a reason that the flow allows, and none left out, after each
/// event of 80 random runs.
#[test]
fn every_default_of_a_random_run_has_its_reason() {
    let mut applied = [0, 0];
    let mut judged = 0;
    let mut waited_for_an_id = 0;
    let mut held = 0;
    for seed in 0..80 {
        let mut walk = Walk::of(Dice(seed));
        for _ in 0..60 {
            walk.step();
        }
        for (sum, count) in applied.iter_mut().zip(walk.applied) {
            *sum += count;
        }
        let of_it = walk.seen.values();
        judged += of_it.map(|of_it| of_it.verdicts.len()).sum::<usize>();
        waited_for_an_id += walk.waited_for_an_id.len();
        held += walk.held;
    }
    assert!(waited_for_an_id >= 5, "{waited_for_an_id}");
    assert!(held >= 50, "{held}");
    assert!(applied.iter().all(|count| *count >= 30), "{applied:?}");
    assert!(judged >= 100, "{judged}");
}
