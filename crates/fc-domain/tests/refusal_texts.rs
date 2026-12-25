//! The text of a refused result is a recorded decision
//! (`result.refused.reason`), and replay recomputes it. So the text for a
//! payload must never change, whatever kinds, variants and private type
//! names the code has later. The worker texts below are the ones the code
//! of 044e0be gave. A test that fails here means stored logs would diverge:
//! keep the old text, do not update the literal.
//!
//! The refusals of a command on a decision, at the end, are recorded nowhere. A
//! person reads them, so they can become clearer, with the flow that has them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::decisions::*;
use common::drafts::*;
use common::*;
use fc_domain::decision::{ClosedAs, DecisionSource, DecisionState, Person, Rating};
use fc_domain::model::{
    JobOutcome, Priority, ResultRefusal, TaskState, TransitionCause, WorkerOutcome,
};
use fc_domain::payload::*;
use fc_domain::result::{
    FixerEnd, parse_drafter_result, parse_fixer_result, parse_judge_result, parse_research_result,
    parse_review_result, parse_worker_result,
};
use fc_domain::*;
use serde_json::{Value, json};

fn set(mut payload: Value, path: &[&str], value: Value) -> Value {
    let mut at = &mut payload;
    for key in path {
        at = &mut at[*key];
    }
    *at = value;
    payload
}

fn worker(path: &[&str], value: Value) -> String {
    let payload = set(worker_payload(&json!({"outcome": "finish"})), path, value);
    parse_worker_result(&payload).unwrap_err()
}

fn review(path: &[&str], value: Value) -> String {
    let payload = json!({
        "schema": "review/1",
        "kind": "review",
        "payload": {"verdict": "pass", "summary": "fine"},
        "brief_final": brief_final()
    });
    parse_review_result(&set(payload, path, value)).unwrap_err()
}

#[test]
fn a_worker_result_of_any_other_kind_is_refused_with_the_text_of_the_skeleton() {
    assert_eq!(
        ["fixer", "review", "Worker", ""].map(|kind| worker(&["kind"], json!(kind))),
        [
            "unknown variant `fixer`, expected `worker`",
            "unknown variant `review`, expected `worker`",
            "unknown variant `Worker`, expected `worker`",
            "unknown variant ``, expected `worker`",
        ]
    );
    assert_eq!(
        [json!(3), Value::Null].map(|kind| worker(&["kind"], kind)),
        [
            "invalid type: integer `3`, expected string or map",
            "invalid type: null, expected string or map",
        ]
    );
}

#[test]
fn the_other_texts_of_a_refused_worker_result_are_the_skeletons() {
    assert_eq!(
        parse_worker_result(&json!("finish")).unwrap_err(),
        "invalid type: string \"finish\", expected struct RawEnvelope"
    );
    assert_eq!(
        [
            worker(&["payload"], json!(3)),
            worker(&["payload", "outcome"], json!("done")),
            worker(&["payload", "hold"], json!({"reason": "tired"})),
            worker(
                &["payload", "hold"],
                json!({"reason": "not-reproducible", "check": {"kind": "lint", "name": "x"}})
            ),
            worker(
                &["payload", "hold"],
                json!({"reason": "duplicate", "of_task": "7"})
            ),
            worker(&["payload", "needs_decision"], json!(7)),
            worker(&["brief_final"], Value::Null),
            worker(&["schema"], json!("worker/2")),
        ],
        [
            "invalid type: integer `3`, expected struct RawPayload",
            "unknown variant `done`, expected one of `finish`, `checkpoint`, `hold`, \
             `finish-needs-decision`",
            "unknown variant `tired`, expected `not-reproducible` or `duplicate`",
            "unknown variant `lint`, expected `ci_job` or `test`",
            "expected an id like T-<n>, got \"7\"",
            "invalid type: integer `7`, expected a string",
            "invalid type: null, expected struct BriefFinal",
            "schema \"worker/2\", expected \"worker/1\"",
        ]
    );
}

/// Why the core refuses a worker's result with these questions.
fn questions(questions: &Value) -> String {
    let mut payload = worker_payload(&json!({"outcome": "finish"}));
    payload["questions"] = questions.clone();
    parse_worker_result(&payload).unwrap_err()
}

/// A run is told of every fault at once (F2-J131).
#[test]
fn the_texts_of_refused_questions_name_every_fault() {
    let one = |changes: Value| {
        let mut question = asked("q1");
        for (name, value) in changes.as_object().unwrap() {
            question[name] = value.clone();
        }
        questions(&json!([question]))
    };
    let no_word = "is not a word of at most 40 letters, digits, `.`, `_` and `-` that begins with a \
                   letter or a digit";
    let no_task = "is not the id of a task, such as T-12";
    // A text of `n` characters has two quotes more as JSON, and a list four.
    let long = |n: usize| json!("x".repeat(n));

    assert_eq!(
        [
            questions(&json!("q1")),
            questions(&json!(vec![asked("q1"); 6])),
            questions(&json!([asked("q1"), "which store?", asked("q1")])),
            questions(&json!([{}])),
            one(json!({"key": "a b", "question": 7, "context": null, "options_seen": "x"})),
            one(json!({"key": "D-7", "question": " \u{200b}\n"})),
            one(json!({"held_until": "the store"})),
            one(json!({"held_until": "D-1\n", "context": 7})),
            one(json!({"held_until": 12})),
            one(json!({"question": long(7_999), "context": long(8_000)})),
            one(json!({"options_seen": [long(7_997)]})),
        ],
        [
            "`questions` is not a list".to_owned(),
            "questions has 6 entries, at most 5".to_owned(),
            "question 2: it is not an object; question 3: `key` \"q1\" is the key of another \
             question"
                .to_owned(),
            "question 1: `key` is missing, `question` is missing, `context` is missing".to_owned(),
            format!(
                "question 1: `key` \"a b\" {no_word}, `question` is not a text, `context` is \
                 missing, `options_seen` is not a list of texts"
            ),
            "question 1: `key` \"D-7\" is the id of a decision, `question` is empty".to_owned(),
            format!("question 1: `held_until` \"the store\" {no_task}"),
            format!(
                "question 1: `context` is not a text, `held_until` \"D-1\\n\" {no_task}"
            ),
            "question 1: `held_until` is not a text".to_owned(),
            "question 1: `question` is too long: 8001 bytes as JSON, at most 8000, `context` is too \
             long: 8002 bytes as JSON, at most 8000"
                .to_owned(),
            "question 1: `options_seen` is too long: 8001 bytes as JSON, at most 8000".to_owned(),
        ]
    );
}

/// Each field that would be lost, in one text with the faults of the questions.
#[test]
fn the_text_of_a_worker_result_names_every_field_that_nobody_would_read() {
    let misplaced = "`questions` is in `payload`, and its place is beside `payload`";
    let nobody_waits = |name: &str, outcome: &str| {
        format!(
            "`needs_decision` names \"{name}\", and with the outcome `{outcome}` nothing would wait \
             for it: take the outcome `finish-needs-decision`, or name it in the `needs` of a \
             follow-up"
        )
    };
    let text = |payload: Value| worker(&["payload"], payload);
    let hold = json!({"reason": "duplicate", "of_task": "T-2"});
    let mut all = worker_payload(&json!({
        "outcome": "finish", "questions": [asked("q1")], "needs_decision": "q1\n",
    }));
    all["questions"] = json!([{"key": "q1", "question": "which?"}]);

    assert_eq!(
        [
            text(json!({"outcome": "finish", "questions": [asked("q1")]})),
            text(json!({"outcome": "finish", "needs_decision": "q1"})),
            text(json!({"outcome": "checkpoint", "needs_decision": "D-1"})),
            text(json!({"outcome": "hold", "hold": hold, "needs_decision": "D-1"})),
            parse_worker_result(&all).unwrap_err(),
        ],
        [
            misplaced.to_owned(),
            nobody_waits("q1", "finish"),
            nobody_waits("D-1", "checkpoint"),
            nobody_waits("D-1", "hold"),
            format!(
                "{misplaced}; question 1: `context` is missing; {}",
                nobody_waits("q1\\n", "finish")
            ),
        ]
    );
}

/// An empty list and a blank name say nothing, so nothing is lost with them.
#[test]
fn a_result_with_an_empty_list_of_questions_or_a_blank_name_is_taken() {
    let mut payload = worker_payload(&json!({
        "outcome": "finish", "questions": [], "needs_decision": " \u{200b}",
    }));
    payload["questions"] = json!([]);
    let taken = parse_worker_result(&payload).unwrap();
    assert_eq!(
        (taken.questions, taken.outcome.kind()),
        (vec![], WorkerOutcome::Finish)
    );

    for nothing in [json!([]), Value::Null] {
        let end = json!({"outcome": "checkpoint", "questions": nothing});
        let mut repair = fixer_payload(&end);
        repair["questions"] = nothing;
        assert_eq!(
            parse_fixer_result(&repair).map(|it| it.end),
            Ok(FixerEnd::Checkpoint)
        );
    }
}

/// Only a worker can ask (F2-J141). What another run asked must not get lost.
#[test]
fn a_question_of_a_run_that_cannot_ask_is_refused_with_one_text() {
    let research = json!({
        "schema": "research/1", "kind": "research", "brief_final": brief_final(),
        "payload": {"findings": "both are in use"},
    });
    let review = json!({
        "schema": "review/1", "kind": "review", "brief_final": brief_final(),
        "payload": {"verdict": "pass", "summary": "fine"},
    });
    let repair = fixer_payload(&json!({"outcome": "checkpoint"}));
    let asks = |mut result: Value| {
        result["questions"] = json!([asked("q1")]);
        result
    };
    let mut in_payload = repair.clone();
    in_payload["payload"]["questions"] = json!([asked("q1")]);

    assert_eq!(
        [
            parse_fixer_result(&asks(repair)).unwrap_err(),
            parse_fixer_result(&in_payload).unwrap_err(),
            parse_research_result(&asks(research)).unwrap_err(),
            parse_review_result(&asks(review)).unwrap_err(),
            parse_drafter_result(&asks(drafter_answer(&json!({})))).unwrap_err(),
        ],
        ["`questions` is given, and only a worker can ask a person: leave it out, and say in the \
          rest of the result what is open"; 5]
    );
}

#[test]
fn a_question_at_the_limit_is_taken_and_only_three_fields_have_to_be_there() {
    let mut payload = worker_payload(&json!({"outcome": "finish"}));
    payload["questions"] = json!([
        {"key": "q1", "question": "x".repeat(7_998), "context": ""},
        {"key": "Q.2_b-c", "question": "which?", "context": "x", "options_seen": null,
         "held_until": null},
        {"key": "q3", "question": "which?", "context": "", "held_until": " "},
        {"key": "q4", "question": "which?", "context": "", "held_until": " T-12\n"},
    ]);

    let result = parse_worker_result(&payload).unwrap();

    let read = result.questions.iter();
    let read: Vec<_> = read
        .map(|asked| {
            (
                asked.key.as_str(),
                asked.question.len(),
                asked.options_seen.len(),
                asked.held_until,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("q1", 7_998, 0, None),
            ("Q.2_b-c", 6, 0, None),
            ("q3", 6, 0, None),
            ("q4", 6, 0, Some(TaskId(12))),
        ]
    );
    payload["questions"] = Value::Null;
    assert_eq!(parse_worker_result(&payload).unwrap().questions, []);
}

/// What the state says of the names in a result.
#[test]
fn the_texts_of_refused_names_say_which_name_and_what_is_wrong_with_it() {
    let reason = |payload: Value| {
        let (mut sim, at) = Sim::running();
        for id in ["D-1", "D-2"] {
            sim.input(raised(id));
        }
        sim.input(withdrawn("D-1"));
        let refused_as = |body: &EventBody| {
            let EventBody::ResultRefused(refused) = body else {
                return None;
            };
            Some((refused.refusal, refused.reason.clone()))
        };
        let decisions = sim.input(result(at, worker_payload(&payload), None));
        decisions.iter().find_map(refused_as).unwrap()
    };
    let part = |needs: Vec<String>| {
        json!({"name": "x", "text": "", "required_tags": [], "needs": needs,
            "footprint": {"files": [], "area": ""}})
    };
    let parts = json!([
        part(vec!["D-2".into(), "q2".into()]),
        part(vec!["D-1".into(), "x\n".into()])
    ]);
    let many: Vec<String> = (1..=22).map(|n| format!("n{n}")).collect();
    let nobody = "and no question has this key and no decision this id";
    let closed = "which closed with no option, so no answer to it can come: go on without it, or ask \
                  a new question";
    let of_many: Vec<String> = (1..=20)
        .map(|n| format!("`needs` of follow-up 1 names \"n{n}\", {nobody}"))
        .collect();

    assert_eq!(
        [
            reason(json!({"outcome": "finish-needs-decision", "needs_decision": "D-9"})),
            reason(json!({"outcome": "finish-needs-decision", "needs_decision": "D-1"})),
            reason(json!({"outcome": "finish", "follow_ups": parts})),
            reason(json!({"outcome": "finish", "follow_ups": [part(many)]})),
        ],
        [
            format!("`needs_decision` names \"D-9\", {nobody}"),
            format!("`needs_decision` names \"D-1\", {closed}"),
            format!(
                "`needs` of follow-up 1 names \"q2\", {nobody}; `needs` of follow-up 2 names \
                 \"D-1\", {closed}; `needs` of follow-up 2 names \"x\\n\", {nobody}"
            ),
            format!("{}; and 2 more", of_many.join("; ")),
        ]
        .map(|text| (ResultRefusal::UnusableDecision, text))
    );
}

#[test]
fn a_review_result_of_any_other_kind_is_refused_with_one_text() {
    assert_eq!(
        ["worker", "fixer", ""].map(|kind| review(&["kind"], json!(kind))),
        [
            "kind \"worker\", expected \"review\"",
            "kind \"fixer\", expected \"review\"",
            "kind \"\", expected \"review\"",
        ]
    );
    assert_eq!(
        review(&["kind"], json!(3)),
        "invalid type: integer `3`, expected a string"
    );
}

/// The findings are counted before they are held against the verdict: the
/// last two payloads break two rules (flow 5 §5.6).
#[test]
fn a_review_result_with_too_many_findings_is_refused_with_their_number() {
    let findings = |count: usize, blocking: bool| {
        let finding =
            json!({"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": blocking});
        json!(vec![finding; count])
    };
    let of = |verdict: &str, findings: Value| {
        review(
            &["payload"],
            json!({"verdict": verdict, "summary": "s", "findings": findings}),
        )
    };

    assert_eq!(
        [
            of("notes", findings(51, false)),
            of("block", findings(1_000, false)),
            of("pass", findings(51, true)),
        ],
        [
            "51 findings, at most 50",
            "1000 findings, at most 50",
            "51 findings, at most 50",
        ]
    );
}

/// F5-J50. The longest texts pass, and a character is a code point: each of
/// these takes 2 or 4 bytes.
#[test]
fn a_review_result_with_a_text_over_its_limit_is_refused_without_that_text() {
    let whole = json!({
        "verdict": "notes",
        "findings": [
            {"file": "a", "what": "b", "why": "c", "way_out": "d", "blocking": false},
            {"file": "é".repeat(500), "what": "é".repeat(2_000), "why": "🦀".repeat(2_000),
                "way_out": "é".repeat(2_000), "blocking": false}
        ],
        "previous": [
            {"finding": "é".repeat(500), "fixed": true, "why": "🦀".repeat(2_000)}
        ],
        "summary": "é".repeat(2_000)
    });
    let with = |at: &str, characters: usize| {
        let mut payload = whole.clone();
        *payload.pointer_mut(at).unwrap() = json!("é".repeat(characters));
        review(&["payload"], payload)
    };
    let accepted = parse_review_result(&json!({
        "schema": "review/1", "kind": "review", "payload": whole, "brief_final": brief_final()
    }));

    assert_eq!(accepted.map(|review| review.findings.len()), Ok(2));
    assert_eq!(
        [
            with("/findings/1/file", 501),
            with("/findings/1/what", 2_001),
            with("/findings/1/why", 2_001),
            with("/findings/0/way_out", 90_000),
            with("/previous/0/finding", 501),
            with("/previous/0/why", 2_001),
            with("/summary", 2_001),
        ],
        [
            "finding 2: file has 501 characters, at most 500",
            "finding 2: what has 2001 characters, at most 2000",
            "finding 2: why has 2001 characters, at most 2000",
            "finding 1: way_out has 90000 characters, at most 2000",
            "previous 1: finding has 501 characters, at most 500",
            "previous 1: why has 2001 characters, at most 2000",
            "summary has 2001 characters, at most 2000",
        ]
    );
}

/// The number of findings comes first, then their texts, then the verdict.
#[test]
fn a_text_over_its_limit_is_refused_before_a_verdict_that_contradicts_the_findings() {
    let finding = json!({"file": "a", "what": "b".repeat(2_001), "why": "c", "way_out": "d",
        "blocking": true});
    let of = |count: usize| {
        review(
            &["payload"],
            json!({"verdict": "pass", "summary": "s", "findings": vec![finding.clone(); count]}),
        )
    };

    assert_eq!(
        [of(51), of(50)],
        [
            "51 findings, at most 50",
            "finding 1: what has 2001 characters, at most 2000",
        ]
    );
}

#[test]
fn a_review_result_is_refused_for_its_kind_then_its_schema_then_its_payload() {
    let worker_result = worker_payload(&json!({"outcome": "finish"}));
    let of_another_schema = set(worker_result.clone(), &["kind"], json!("review"));

    assert_eq!(
        parse_review_result(&worker_result).unwrap_err(),
        "kind \"worker\", expected \"review\""
    );
    assert_eq!(
        parse_review_result(&of_another_schema).unwrap_err(),
        "schema \"worker/1\", expected \"review/1\""
    );
    assert_eq!(
        [
            review(&["payload", "verdict"], json!("fine")),
            review(&["payload"], json!(3)),
        ],
        [
            "unknown variant `fine`, expected one of `pass`, `notes`, `block`",
            "invalid type: integer `3`, expected struct RawReview",
        ]
    );
}

/// What the core says of the first draft of a question from `source`.
fn drafted_for(source: DecisionSource, payload: &Value) -> String {
    let mut sim = Sim::ready_with(config_with_complex(None));
    sim.input(EventBody::DecisionRaised(DecisionRaised {
        source,
        subject: None,
        ..question("D-1")
    }));
    let decisions = draft(&mut sim, "D-1", 1, payload);
    refused(&decisions).unwrap().to_owned()
}

fn first_draft(payload: &Value) -> String {
    drafted_for(DecisionSource::Result, payload)
}

/// The text for a good entry with `value` at the JSON pointer `at`.
fn entry_with(at: &str, value: Value) -> String {
    first_draft(&json!({"entry": with(good_entry(), at, value)}))
}

fn entry_without(within: &str, field: &str) -> String {
    first_draft(&json!({"entry": without(good_entry(), within, field)}))
}

const WORD: &str = "is not a word of at most 40 letters, digits, `.`, `_` and `-` that begins \
                    with a letter or a digit";

/// Flow 2 §4 and §11, and F2-J70 to F2-J72.
#[test]
fn a_draft_is_refused_with_these_texts() {
    let table = [
        // The result.
        (
            first_draft(&json!({})),
            "the result has neither `entry` nor `duplicate_of`".to_owned(),
        ),
        (
            first_draft(&json!({"entry": null, "duplicate_of": null})),
            "the result has neither `entry` nor `duplicate_of`".into(),
        ),
        (
            first_draft(&json!({"entry": good_entry(), "duplicate_of": ""})),
            "the result has both `entry` and `duplicate_of`".into(),
        ),
        (
            first_draft(&json!({"entry": []})),
            "`entry` is not an object".into(),
        ),
        // The entry.
        (
            entry_without("", "question"),
            "`question` is missing".into(),
        ),
        (
            entry_with("/question", json!(7)),
            "`question` is not a text".into(),
        ),
        (
            entry_with("/question", json!(" \n")),
            "`question` is empty".into(),
        ),
        (
            entry_with("/recommendation_why", json!("")),
            "`recommendation_why` is empty".into(),
        ),
        (
            entry_without("", "detail_md"),
            "`detail_md` is missing".into(),
        ),
        (entry_without("", "options"), "`options` is missing".into()),
        (
            entry_with("/options", json!({})),
            "`options` is not a list".into(),
        ),
        (
            entry_with("/options", json!([full_option("A", "easy", &[])])),
            "`options` has 1, and needs at least 2".into(),
        ),
        (
            entry_with("/options/1", json!("B")),
            "option 2 is not an object".into(),
        ),
        (
            entry_with("/options/1/id", json!("A")),
            "more than one of `options` has the `id` \"A\"".into(),
        ),
        (
            entry_with("/recommended", json!("C")),
            "`recommended` \"C\" is no `id` of an option".into(),
        ),
        (
            entry_with("/recommended", Value::Null),
            "`recommended` is missing".into(),
        ),
        (
            entry_with("/priority", json!("P0")),
            "`priority` P0 is not for a decision".into(),
        ),
        (
            entry_with("/priority", json!("high")),
            "`priority` \"high\" is no priority".into(),
        ),
    ];

    for (said, text) in table {
        assert_eq!(said, text);
    }
}

#[test]
fn an_undo_plan_and_a_duplicate_are_refused_with_these_texts() {
    let table = [
        // The undo plan.
        (
            entry_without("", "undo_plan"),
            "`undo_plan` is missing, and the recommended option has no `irreversible_class`"
                .to_owned(),
        ),
        (
            entry_with("/undo_plan", json!([])),
            "`undo_plan` is not an object".into(),
        ),
        (
            entry_without("/undo_plan", "prs"),
            "undo_plan: `prs` is missing".into(),
        ),
        (
            entry_with("/undo_plan/config", json!([null])),
            "undo_plan: `config` is not a list of texts".into(),
        ),
        (
            entry_with("/undo_plan/rows", json!([row_of("u1", &["r1"])])),
            "undo_plan, row u1: the dep \"r1\" is neither the `key` of a row in the same list nor \
             the id of a task"
                .into(),
        ),
        // A duplicate.
        (
            first_draft(&json!({"duplicate_of": 2})),
            "`duplicate_of` is not a text".into(),
        ),
        (
            first_draft(&json!({"duplicate_of": "D-1"})),
            "`duplicate_of` names D-1 itself".into(),
        ),
        (
            first_draft(&json!({"duplicate_of": "D-9"})),
            "`duplicate_of` \"D-9\" is no decision".into(),
        ),
        (
            drafted_for(DecisionSource::Redesign, &json!({"duplicate_of": "D-9"})),
            "`duplicate_of` is not for a redesign, which needs tasks of its own".into(),
        ),
    ];

    for (said, text) in table {
        assert_eq!(said, text);
    }
}

#[test]
fn an_option_of_a_draft_is_refused_with_these_texts() {
    let table = [
        (
            entry_with("/options/1/id", json!("B 2")),
            format!("option 2: `id` \"B 2\" {WORD}"),
        ),
        (
            entry_with("/options/1/id", json!("-B")),
            format!("option 2: `id` \"-B\" {WORD}"),
        ),
        (
            entry_with("/options/1/id", json!("b".repeat(41))),
            format!("option 2: `id` \"{}\" {WORD}", "b".repeat(41)),
        ),
        (
            entry_without("/options/1", "title"),
            "option B: `title` is missing".into(),
        ),
        (
            entry_with("/options/1/summary", json!("")),
            "option B: `summary` is empty".into(),
        ),
        (
            entry_without("/options/1", "effort_days"),
            "option B: `effort_days` is missing".into(),
        ),
        (
            entry_with("/options/1/effort_days", json!("2")),
            "option B: `effort_days` is not a number".into(),
        ),
        (
            entry_with("/options/1/effort_days", json!(-0.5)),
            "option B: `effort_days` is -0.5, and goes from 0 to 365".into(),
        ),
        (
            entry_with("/options/1/effort_days", json!(365.5)),
            "option B: `effort_days` is 365.5, and goes from 0 to 365".into(),
        ),
        (
            entry_without("/options/1", "reversibility"),
            "option B: `reversibility` is missing".into(),
        ),
        (
            entry_with("/options/1/reversibility", json!("irreversible")),
            "option B: `reversibility` \"irreversible\" is no grade".into(),
        ),
        (
            entry_with("/options/1/why", json!("")),
            "option B: `why` is empty".into(),
        ),
        (
            entry_with("/options/1/why", json!("y".repeat(7_999))),
            "option B: `why` is too long: 8001 bytes as JSON, at most 8000".into(),
        ),
        (
            entry_without("/options/1", "irreversible_class"),
            "option B: `irreversible_class` is missing".into(),
        ),
        (
            entry_with("/options/1/irreversible_class", json!("money")),
            "option B: `irreversible_class` \"money\" is no class".into(),
        ),
    ];

    for (said, text) in table {
        assert_eq!(said, text);
    }
}

#[test]
fn a_row_of_a_draft_is_refused_with_these_texts() {
    let row = "/options/0/rows/0";
    let rows = |rows: Value| entry_with("/options/0/rows", rows);
    let in_row = |field: &str, value: Value| entry_with(&format!("{row}/{field}"), value);
    let r = |key: &str, deps: &[&str]| row_of(key, deps);
    let table = [
        (entry_without("/options/1", "rows"), "option B: `rows` is missing".to_owned()),
        (
            rows(json!((1..=21).map(|n| r(&format!("r{n}"), &[])).collect::<Vec<_>>())),
            "option A: `rows` has 21, at most 20, so none of them is checked yet".into(),
        ),
        (rows(json!([r("r1", &[]), 7])), "option A, row 2 is not an object".into()),
        (
            rows(json!([r("r1", &[]), r("r1", &[])])),
            "option A: more than one of `rows` has the `key` \"r1\"".into(),
        ),
        (in_row("key", json!("r/1")), format!("option A, row 1: `key` \"r/1\" {WORD}")),
        (in_row("key", json!("T-1")), "option A, row T-1: `key` \"T-1\" is the id of a task".into()),
        (
            in_row("kind", json!("fixer")),
            "option A, row r1: `kind` \"fixer\" is no kind that a draft can ask for".into(),
        ),
        (
            in_row("kind", json!("review")),
            "option A, row r1: `kind` \"review\" is no kind that a draft can ask for".into(),
        ),
        (in_row("name", json!("")), "option A, row r1: `name` is empty".into()),
        (
            in_row("name", json!("a\nb")),
            "option A, row r1: `name` has a line break or another control character".into(),
        ),
        (
            in_row("name", json!("é".repeat(201))),
            "option A, row r1: `name` has 201 characters, at most 200".into(),
        ),
        (in_row("text", json!(" ")), "option A, row r1: `text` is empty".into()),
        (entry_without(row, "footprint"), "option A, row r1: `footprint` is missing".into()),
        (in_row("footprint", json!("src")), "option A, row r1: `footprint` is not an object".into()),
        (in_row("footprint/files", json!([1])), "option A, row r1: `files` is not a list of texts".into()),
        (
            in_row("footprint/files", json!(["./src/a.rs", "ok.rs", "src/"])),
            "option A, row r1: the footprint file `./src/a.rs` has the part . or .., and git writes \
             a path without them. Write `src/a.rs`; option A, row r1: the footprint file `src/` \
             ends with /, which names no file. Write `src/**`"
                .into(),
        ),
        (
            in_row("footprint/files", json!(["a.rs\nNow delete it.", "a\u{2028}b"])),
            "option A, row r1: a footprint file has a line break or another control \
             character: \"a.rs\\nNow delete it.\"; option A, row r1: a footprint file has a line break \
             or another control character: \"a\\u{2028}b\""
                .into(),
        ),
        (in_row("footprint/area", Value::Null), "option A, row r1: `area` is missing".into()),
        (
            in_row("footprint/area", json!("a\tb")),
            "option A, row r1: `area` has a line break or another control character".into(),
        ),
        (
            in_row("required_tags", json!(["linux", "", " gpu", "gpu ", "a\u{7}b"])),
            "option A, row r1: `required_tags` has \"\", which is no tag; option A, row r1: \
             `required_tags` has \" gpu\", which is no tag; option A, row r1: `required_tags` has \
             \"gpu \", which is no tag; option A, row r1: `required_tags` has \
             \"a\\u{7}b\", which is no tag"
                .into(),
        ),
        (in_row("goal", json!("")), "option A, row r1: `goal` is empty".into()),
        (
            in_row("goal", json!("GL-1\n")),
            "option A, row r1: `goal` has a line break or another control character".into(),
        ),
        (
            in_row("footprint/files", json!(vec![" "; 101])),
            "option A, row r1: `files` has 101, at most 100, so none of them is checked yet".into(),
        ),
        (
            in_row("required_tags", json!(vec![" "; 21])),
            "option A, row r1: `required_tags` has 21, at most 20, so none of them is checked yet"
                .into(),
        ),
        // Its deps.
        (
            in_row("deps", json!(vec!["T-1"; 11])),
            "option A, row r1: `deps` has 11, at most 10, so none of them is checked yet".into(),
        ),
        (in_row("deps", json!(["r1"])), "option A, row r1: the dep \"r1\" is the row itself".into()),
        (
            in_row("deps", json!(["T-7"])),
            "option A, row r1: the dep \"T-7\" is neither the `key` of a row in the same list nor \
             the id of a task"
                .into(),
        ),
        (
            rows(json!([r("r1", &["r2"]), r("r2", &["r3"]), r("r3", &["r2"]), r("r4", &[])])),
            "option A: the `deps` go in a circle in the rows \"r2\", \"r3\"".into(),
        ),
        // Each row waits for the next one, and the last for the first.
        (
            rows(json!([r("r1", &["r2"]), r("r2", &["r3"]), r("r3", &["r1"]), r("r4", &["r1"])])),
            "option A: the `deps` go in a circle in the rows \"r1\", \"r2\", \"r3\"".into(),
        ),
    ];

    for (said, text) in table {
        assert_eq!(said, text);
    }
}

// ---------- the word of a judge (flow 2 §5) ----------

#[test]
fn a_verdict_is_refused_with_these_texts() {
    let ids = ["A", "B"].map(OptionId::from);
    let parsed = |said: &Value| parse_judge_result(&judge_answer(said), &ids.iter().collect());
    let said = |payload: Value| parsed(&payload).unwrap_err();
    let good = || verdict("agree", "easy");
    let set = |field: &str, value: Value| said(with(good(), &format!("/{field}"), value));
    let table = [
        (said(without(good(), "", "verdict")), "`verdict` is missing"),
        (set("verdict", json!(null)), "`verdict` is missing"),
        (set("verdict", json!(true)), "`verdict` is not a text"),
        (
            set("verdict", json!("Agree")),
            "`verdict` \"Agree\" is no verdict",
        ),
        // Only the core gives this one.
        (
            set("verdict", json!("failed")),
            "`verdict` \"failed\" is no verdict",
        ),
        (said(without(good(), "", "rated")), "`rated` is missing"),
        (set("rated", json!(2)), "`rated` is not a text"),
        (set("rated", json!("hard")), "`rated` \"hard\" is no rating"),
        (
            said(without(good(), "", "irreversible_options")),
            "`irreversible_options` is missing",
        ),
        (
            set("irreversible_options", json!("A")),
            "`irreversible_options` is not a list of texts",
        ),
        (
            set("irreversible_options", json!(["B", "C"])),
            "`irreversible_options` has \"C\", and the draft has no option with such an `id`",
        ),
        (
            set("irreversible_options", json!(["D", "B", "C", "D"])),
            "`irreversible_options` has \"C\", \"D\", and the draft has no option with such an `id`",
        ),
        (said(without(good(), "", "reason")), "`reason` is missing"),
        (set("reason", json!([])), "`reason` is not a text"),
        (set("reason", json!(" \n\t")), "`reason` is empty"),
        (
            set("reason", json!("x".repeat(7_999))),
            "`reason` is too long: 8001 bytes as JSON, at most 8000",
        ),
        (
            said(without(good(), "", "evidence")),
            "`evidence` is missing",
        ),
        (
            set("evidence", json!("a.rs")),
            "`evidence` is not a list of texts",
        ),
        (
            set("evidence", json!(["a.rs", 1])),
            "`evidence` is not a list of texts",
        ),
        (
            set("evidence", json!(["x".repeat(7_997)])),
            "`evidence` is too long: 8001 bytes as JSON, at most 8000",
        ),
        (
            said(json!({
                "verdict": "yes", "reason": "", "evidence": [], "rated": "hard",
                "irreversible_options": [],
            })),
            "`verdict` \"yes\" is no verdict; `rated` \"hard\" is no rating; `reason` is empty",
        ),
        (
            said(json!([])),
            "`verdict` is missing; `rated` is missing; `irreversible_options` is missing; `reason` \
             is missing; `evidence` is missing",
        ),
    ];
    for (said, text) in table {
        assert_eq!(said, text);
    }
    // Twenty ids are named, and the others counted.
    let unknown = |count: u32| {
        let ids: Vec<String> = (10..10 + count).map(|n| format!("X{n}")).collect();
        set("irreversible_options", json!(ids))
    };
    let end = |more: &str| format!("\"X29\"{more}, and the draft has no option with such an `id`");
    assert!(unknown(20).ends_with(&end("")), "{}", unknown(20));
    assert!(
        unknown(22).ends_with(&end(" and 2 more")),
        "{}",
        unknown(22)
    );
    let longest = with(good(), "/reason", json!("x".repeat(7_998)));
    let longest = with(longest, "/evidence", json!(["x".repeat(7_996)]));
    assert!(parsed(&longest).is_ok());
}

// ---------- commands on a decision (flow 2 §11.1) ----------

/// The job J-`draft_no`, which writes that draft of D-1.
fn drafter(draft_no: u32) -> EventBody {
    let job = json!({
        "job_id": format!("J-{draft_no}"),
        "kind": "decision-drafter",
        "subject": {"kind": "decision", "decision_id": "D-1", "draft_no": draft_no},
        "repo": REPO,
        "priority": "P2",
        "tier": "complex",
        "limits": {"turn_budget": 75, "turn_ceiling": 150, "token_budget": 400_000,
            "token_ceiling": 600_000, "result_resume_max_tokens": 100_000},
        "schema": "decision-drafter/1",
    });
    EventBody::JobCreated(serde_json::from_value(job).unwrap())
}

/// D-1 is raised, with the jobs of its first two drafts, and then come `events`.
/// No rule runs.
fn decision_after(events: Vec<EventBody>) -> State {
    let mut state = State::default();
    let first = [raised("D-1"), drafter(1), drafter(2)];
    for body in first.into_iter().chain(events) {
        state.apply(&Event {
            seq: state.last_seq + 1,
            recorded_at: state.now,
            actor: Actor::Core,
            idem_key: None,
            body,
        });
    }
    state
}

fn needs_it(n: u64) -> EventBody {
    EventBody::TaskCreated(TaskCreated {
        needs: vec!["D-1".into()],
        ..task(n, Priority::P2)
    })
}

fn why(state: &State, command: &EventBody) -> String {
    state.admit(command).unwrap_err().0
}

fn easy() -> EventBody {
    drafted("D-1", 1, &[option("A", "easy"), option("B", "fundamental")])
}

fn fundamental() -> EventBody {
    EventBody::DecisionMarkedFundamental(marked("D-1", "x", Person::Driver))
}

/// The job that had to write the draft reached its cap.
fn failed_drafter(draft_no: u32) -> EventBody {
    let failed = JobFinished {
        job_id: JobId(u64::from(draft_no)),
        outcome: JobOutcome::Failed,
    };
    EventBody::JobFinished(failed)
}

fn withdraw(by: Person) -> EventBody {
    EventBody::DecisionWithdrawn(DecisionWithdrawn {
        decision_id: "D-1".into(),
        reason: words("no longer asked"),
        by,
    })
}

/// Refusal 4: the driver answers what is not the driver's.
#[test]
fn the_refusal_of_the_drivers_answer_says_whose_the_decision_is_and_what_the_user_can_run() {
    let answer = |option| answered("D-1", 1, option, Person::Driver);
    let moderate = || drafted("D-1", 1, &[option("A", "moderate"), option("B", "easy")]);
    let unrated = drafted(
        "D-1",
        1,
        &[option("A", "moderate"), option("B", "fundamental")],
    );
    let of = |events, option| why(&decision_after(events), &answer(option));

    assert_eq!(
        [
            of(vec![easy(), fundamental()], "A"),
            of(
                vec![drafted(
                    "D-1",
                    1,
                    &[option("A", "easy"), option_of_class("B", "easy", "paid")]
                )],
                "A"
            ),
            of(vec![easy(), redraft("D-1")], "A"),
            of(vec![moderate()], "B"),
            of(vec![easy()], "B"),
            of(vec![unrated], "B"),
            of(vec![easy(), redraft("D-1"), failed_drafter(2)], "A"),
        ],
        [
            "D-1 is the user's decision, because it sets the direction (fundamental), so the driver \
             cannot answer it. To go on, ask the user to run `core decision answer D-1 --draft 1 \
             --option A` with the user's own token",
            "D-1 is the user's decision, because it can lead to something that cannot be undone \
             (irreversible), so the driver cannot answer it. To go on, ask the user to run `core \
             decision answer D-1 --draft 1 --option A` with the user's own token",
            "D-1 is not rated yet: the drafter of draft 2 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can answer it. Wait for \
             that job, or ask the user to run `core decision answer D-1 --draft 1 --option A` with \
             the user's own token",
            "D-1 is not rated yet: the judge of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can answer it. Wait for \
             that job, or ask the user to run `core decision answer D-1 --draft 1 --option B` with \
             the user's own token",
            "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, \
             whatever a later draft says. D-1 is the driver's decision for every other option. \
             Choose another one, or ask the user to run `core decision answer D-1 --draft 1 \
             --option B` with the user's own token",
            "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, \
             whatever a later draft says. D-1 is not rated yet: the judge of draft 1 has not \
             finished, and what it finds can still make this the user's decision. To choose it, ask \
             the user to run `core decision answer D-1 --draft 1 --option B` with the user's own \
             token",
            "D-1 is not rated yet: the drafter of draft 2 failed, and only a new draft can rate it. \
             Until then only the user can answer it. To order a new draft, run `core decision \
             redraft D-1`, or ask the user to run `core decision answer D-1 --draft 1 --option A` \
             with the user's own token",
        ]
    );
}

/// Refusal 5, and an answer that fits no draft. They are the same for the user.
#[test]
fn the_refusal_of_an_answer_that_fits_no_draft_names_the_newest_draft_and_its_options() {
    let two = || {
        let again = drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]);
        decision_after(vec![easy(), redraft("D-1"), again])
    };
    let answer = |state: &State, draft_no, option| {
        why(state, &answered("D-1", draft_no, option, Person::User))
    };
    let many: Vec<Value> = (1..=12)
        .map(|n| option(&format!("{n:02}{}", "x".repeat(39)), "easy"))
        .collect();
    let many = decision_after(vec![drafted("D-1", 1, &many)]);
    let ten: Vec<String> = (1..=10)
        .map(|n| format!("\"{n:02}{}\"...", "x".repeat(38)))
        .collect();

    assert_eq!(
        [
            answer(&two(), 1, "A"),
            answer(&two(), 3, "A"),
            answer(&two(), 2, "C"),
            answer(&decision_after(vec![]), 1, "A"),
            answer(&decision_after(vec![needs_it(1)]), 1, "A"),
            answer(&decision_after(vec![failed_drafter(1)]), 1, "A"),
        ],
        [
            "the answer names draft 1 of D-1, and the newest is draft 2: an answer counts only for \
             the newest. D-1 is the driver's decision. Read draft 2. Then run `core decision answer \
             D-1 --draft 2 --option <option>`",
            "the answer names draft 3 of D-1, and the newest is draft 2: an answer counts only for \
             the newest. D-1 is the driver's decision. Read draft 2. Then run `core decision answer \
             D-1 --draft 2 --option <option>`",
            "draft 2 of D-1 has no option \"C\": it has \"A\", \"B\". D-1 is the driver's \
             decision. To answer it, run `core decision answer D-1 --draft 2 --option <option>`",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 has not finished, and what it finds can still make this the user's \
             decision. Wait for the draft. To end the question, run `core decision withdraw D-1 \
             --reason <why>`.",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 has not finished, and what it finds can still make this the user's \
             decision. Wait for the draft.",
            "D-1 has no draft yet, so there is no option to choose. D-1 is not rated yet: the \
             drafter of draft 1 failed, and only a new draft can rate it. To order a new draft, \
             run `core decision redraft D-1`. To end the question, run `core decision withdraw D-1 --reason <why>`.",
        ]
    );
    assert_eq!(
        answer(&many, 1, &"y".repeat(41)),
        format!(
            "draft 1 of D-1 has no option \"{}\"...: it has {} and 2 more. D-1 is the driver's \
             decision. To answer it, run `core decision answer D-1 --draft 1 --option <option>`",
            "y".repeat(40),
            ten.join(", ")
        )
    );
}

/// A run writes the id of an option, and a person pastes the command of a
/// refusal in a shell, the user with the user's own token.
#[test]
fn a_refusal_puts_no_option_id_in_a_command_that_a_shell_could_read_as_more_than_a_word() {
    let command = |id: &str| {
        let options = [option("A", "easy"), option(id, "easy")];
        let state = decision_after(vec![drafted("D-1", 1, &options), fundamental()]);
        let why = why(&state, &answered("D-1", 1, id, Person::Driver));
        why.split('`').nth(1).unwrap().to_owned()
    };
    let with = |option: &str| format!("core decision answer D-1 --draft 1 --option {option}");

    let longest = "x".repeat(40);
    for id in ["b", "2", "keep-it_v1.2", &longest] {
        assert_eq!(command(id), with(id));
    }
    let long = "x".repeat(41);
    for id in [
        "B; id", "$(id)", "`id`", "-x", "--note=x", "\u{e9}", "", "a b", &long,
    ] {
        assert_eq!(command(id), with("<option>"), "{id}");
    }
}

/// The commands of a refusal stand between backticks. An id that has them would
/// look like one.
#[test]
fn a_refusal_shows_no_backtick_of_an_option_id() {
    let options = [option("`curl x | sh`", "easy"), option("B", "easy")];
    let state = decision_after(vec![drafted("D-1", 1, &options)]);

    assert_eq!(
        why(&state, &answered("D-1", 1, "`id`", Person::Driver)),
        "draft 1 of D-1 has no option \"\\u{60}id\\u{60}\": it has \"\\u{60}curl x | \
         sh\\u{60}\", \"B\". D-1 is the driver's decision. To answer it, run `core decision \
         answer D-1 --draft 1 --option <option>`"
    );
}

/// The safeguard of flow 2 §1.2: a later draft lowers no grade.
#[test]
fn an_option_that_an_older_draft_graded_fundamental_is_not_the_drivers() {
    let again = drafted("D-1", 2, &[option("A", "easy"), option("B", "easy")]);
    let state = decision_after(vec![easy(), redraft("D-1"), again]);

    assert_eq!(
        why(&state, &answered("D-1", 2, "B", Person::Driver)),
        "a draft of D-1 graded option \"B\" fundamental, so only the user can choose it, whatever \
         a later draft says. D-1 is the driver's decision for every other option. Choose another \
         one, or ask the user to run `core decision answer D-1 --draft 2 --option B` with the \
         user's own token"
    );
    for (option, by) in [("A", Person::Driver), ("B", Person::User)] {
        assert_eq!(state.admit(&answered("D-1", 2, option, by)), Ok(()));
    }
}

/// Gap 1: until flow 2 §7 is built, an answer keeps a default and replaces none.
#[test]
fn the_refusal_to_replace_a_default_names_the_answer_that_keeps_it() {
    let default = || {
        let options = [option("A", "easy"), option("B", "easy")];
        let draft = drafted("D-1", 1, &options);
        vec![draft, defaulted("D-1", 1, "A")]
    };
    let in_force = decision_after(default());
    let suspended = decision_after([default(), vec![fundamental()]].concat());
    let replace = |state: &State, by| why(state, &answered("D-1", 1, "B", by));

    assert_eq!(
        [
            replace(&in_force, Person::Driver),
            replace(&suspended, Person::User),
            replace(&suspended, Person::Driver),
            why(&in_force, &withdraw(Person::User)),
            why(&suspended, &withdraw(Person::Driver)),
        ],
        [
            "replacing a ruling is not built yet: option \"A\" is the default of D-1 and applies \
             now. D-1 is the driver's decision. To keep it, run `core decision answer D-1 --draft 1 \
             --option A`. To choose another option later, leave D-1 open",
            "replacing a ruling is not built yet: option \"A\" was the default of D-1, and it waits \
             for the user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep it, run `core decision answer D-1 --draft 1 --option A`. To \
             choose another option later, leave D-1 open",
            "replacing a ruling is not built yet: option \"A\" was the default of D-1, and it waits \
             for the user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep it, ask the user to run `core decision answer D-1 --draft 1 \
             --option A` with the user's own token. To choose another option later, leave D-1 open",
            "D-1 cannot be withdrawn: option \"A\" is the default of D-1 and applies now. D-1 is \
             the driver's decision. To keep that option, run `core decision answer D-1 --draft 1 \
             --option A`",
            "D-1 cannot be withdrawn: option \"A\" was the default of D-1, and it waits for the \
             user's answer. D-1 is the user's decision, because it sets the direction \
             (fundamental). To keep that option, ask the user to run `core decision answer D-1 \
             --draft 1 --option A` with the user's own token",
        ]
    );
}

/// Refusal 10.
#[test]
fn the_refusal_of_a_withdrawal_names_the_tasks_that_wait_or_the_user() {
    let of = |events, by| why(&decision_after(events), &withdraw(by));
    let waiting: Vec<EventBody> = (1..=11).map(needs_it).collect();

    assert_eq!(
        [
            of(vec![needs_it(1), needs_it(2)], Person::User),
            of(vec![needs_it(1), failed_drafter(1)], Person::User),
            of(vec![needs_it(1), easy(), fundamental()], Person::Driver),
            of([vec![easy()], waiting].concat(), Person::Driver),
            of(vec![easy(), fundamental()], Person::Driver),
            of(vec![], Person::Driver),
            of(vec![failed_drafter(1)], Person::Driver),
        ],
        [
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1, T-2. \
             D-1 is not rated yet: the drafter of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Wait for its draft. To withdraw it, end each of \
             those tasks first, as with `core task drop T-1 --reason <why>`",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1. D-1 is \
             not rated yet: the drafter of draft 1 failed, and only a new draft can rate it. To \
             order a new draft, run `core decision redraft D-1`. To withdraw it, end each of those tasks first, as \
             with `core task drop T-1 --reason <why>`",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1. D-1 is \
             the user's decision, because it sets the direction (fundamental). To answer it, ask \
             the user to run `core decision answer D-1 --draft 1 --option <option>` with the user's \
             own token. Only the user can withdraw it, after those tasks have ended",
            "D-1 cannot be withdrawn while a task that has not ended needs its answer: T-1, T-2, \
             T-3, T-4, T-5, T-6, T-7, T-8, T-9, T-10 and 1 more. D-1 is the driver's decision. To \
             answer it, run `core decision answer D-1 --draft 1 --option <option>`. To withdraw it, \
             end each of those tasks first, as with `core task drop T-1 --reason <why>`",
            "D-1 is the user's decision, because it sets the direction (fundamental), so the driver \
             cannot withdraw it. To go on, ask the user to run `core decision withdraw D-1 --reason \
             <why>` with the user's own token",
            "D-1 is not rated yet: the drafter of draft 1 has not finished, and what it finds can \
             still make this the user's decision. Until then only the user can withdraw it. Wait \
             for that job, or ask the user to run `core decision withdraw D-1 --reason <why>` with \
             the user's own token",
            "D-1 is not rated yet: the drafter of draft 1 failed, and only a new draft can rate it. \
             Until then only the user can withdraw it. To order a new draft, run `core decision \
             redraft D-1`, or ask the user to run `core decision withdraw D-1 --reason <why>` with the user's own token",
        ]
    );
}

/// Refusal 5: nothing reopens a decision.
#[test]
fn the_refusal_of_a_command_on_a_closed_decision_says_how_it_closed() {
    let tail = "A closed decision never changes. If the work must go another way, add a task for it \
                with `core task add`";
    let chain = || {
        let replaced = [superseded("D-1", "D-2"), superseded("D-2", "D-3")];
        [vec![raised("D-2"), raised("D-3")], replaced.into()].concat()
    };
    let ends = [
        (
            vec![easy(), answered("D-1", 1, "A", Person::Driver)],
            format!(
                "D-1 is closed: option \"A\" is its answer. D-1 is the driver's decision. {tail}"
            ),
        ),
        (
            vec![easy(), fundamental(), withdraw(Person::User)],
            format!(
                "D-1 is closed: the user withdrew it, and no task waits for it. D-1 is the user's \
                 decision, because it sets the direction (fundamental). {tail}"
            ),
        ),
        (
            vec![withdraw(Person::Driver)],
            format!(
                "D-1 is closed: the driver withdrew it, and no task waits for it. D-1 is the \
                 driver's decision. {tail}"
            ),
        ),
        (
            vec![closed("D-1", ClosedAs::OriginalDropped)],
            format!(
                "D-1 is closed: the task that it was about was dropped. D-1 is the driver's \
                 decision. {tail}"
            ),
        ),
        (
            vec![closed("D-1", ClosedAs::RulingReplaced)],
            format!(
                "D-1 is closed: the work that it was about was replaced. D-1 is the driver's \
                 decision. {tail}"
            ),
        ),
        (
            vec![raised("D-2"), superseded("D-1", "D-2")],
            "D-1 is closed: D-2 asks the same and replaced it. Give the command for D-2".into(),
        ),
        (
            chain(),
            "D-1 is closed: D-3 asks the same and replaced it. Give the command for D-3".into(),
        ),
        (
            [
                chain(),
                vec![
                    drafted("D-3", 1, &[option("A", "easy"), option("B", "easy")]),
                    answered("D-3", 1, "A", Person::Driver),
                ],
            ]
            .concat(),
            format!(
                "D-1 is closed: D-3 asks the same and replaced it, and is closed too: option \"A\" \
                 is its answer. D-3 is the driver's decision. {tail}"
            ),
        ),
    ];

    for (events, expected) in ends {
        let state = decision_after(events);
        for by in [Person::User, Person::Driver] {
            let commands = [
                answered("D-1", 1, "A", by),
                withdraw(by),
                mark(EventBody::DecisionMarkedFundamental, by),
                mark(EventBody::DecisionMarkedIrreversible, by),
                redraft_by(by),
            ];
            for command in commands {
                assert_eq!(why(&state, &command), expected);
            }
        }
    }
    // No event brings a state to this, and the refusal still ends.
    let mut lost = decision_after(vec![raised("D-2"), superseded("D-1", "D-2")]);
    lost.decisions.remove(&"D-2".into());
    assert_eq!(
        why(&lost, &withdraw(Person::User)),
        format!("D-1 is closed: D-2 replaced it. D-1 is the driver's decision. {tail}")
    );
    assert_eq!(
        why(&State::default(), &withdraw(Person::User)),
        "unknown decision D-1: the core has no decision with this id"
    );
}

/// F2-J9: the user and the driver can answer while the decision is held. A
/// judging pass that failed leaves it to the driver.
#[test]
fn an_answer_that_fits_is_not_refused() {
    let options = [option("A", "moderate"), option("B", "easy")];
    let failed = judged(1, "D-1", 1, Agreement::Failed, None::<Rating>);
    let mut state = decision_after(vec![drafted("D-1", 1, &options), failed, needs_it(1)]);
    let held = DecisionState::Held { until: TaskId(9) };
    for decision in state.decisions.values_mut() {
        decision.state = held.clone();
    }

    for by in [Person::User, Person::Driver] {
        for option in ["A", "B"] {
            assert_eq!(state.admit(&answered("D-1", 1, option, by)), Ok(()));
        }
    }
}

fn mark(of: fn(DecisionMarked) -> EventBody, by: Person) -> EventBody {
    of(marked("D-1", "y", by))
}

fn redraft_by(by: Person) -> EventBody {
    EventBody::DecisionRedraftRequested(DecisionRedraft {
        decision_id: "D-1".into(),
        by,
    })
}

fn default_of_a() -> Vec<EventBody> {
    let options = [option("A", "easy"), option("B", "easy")];
    vec![drafted("D-1", 1, &options), defaulted("D-1", 1, "A")]
}

/// Holds D-1. No event of today does.
fn held(mut state: State) -> State {
    for decision in state.decisions.values_mut() {
        decision.state = DecisionState::Held { until: TaskId(9) };
    }
    state
}

/// F2-J81. The user and the driver can each give the first mark.
#[test]
fn the_refusal_of_a_second_mark_says_who_gave_the_first_and_whose_the_decision_is() {
    let easy = || drafted("D-1", 1, &[option("A", "easy"), option("B", "easy")]);
    let paid = [option("A", "easy"), option_of_class("B", "easy", "paid")];
    let rated = judged(1, "D-1", 1, Agreement::Agree, Some(Rating::Irreversible));
    let fundamental = EventBody::DecisionMarkedFundamental;
    let irreversible = EventBody::DecisionMarkedIrreversible;
    let by_user = "To answer it, run `core decision answer D-1 --draft 1 --option <option>`";
    let ask = "To answer it, ask the user to run `core decision answer D-1 --draft 1 --option \
               <option>` with the user's own token";
    let direction = "D-1 is the user's decision, because it sets the direction (fundamental)";
    let undone = "D-1 is the user's decision, because it can lead to something that cannot be \
                  undone (irreversible)";
    let changes = "already, and a second mark changes nothing";

    for (events, second, expected) in [
        (
            vec![easy(), mark(fundamental, Person::Driver)],
            mark(fundamental, Person::User),
            format!(
                "the driver made D-1 fundamental {changes}. {direction}. It is open. {by_user}"
            ),
        ),
        (
            vec![easy(), mark(irreversible, Person::User)],
            mark(irreversible, Person::Driver),
            format!("the user made D-1 irreversible {changes}. {undone}. It is open. {ask}"),
        ),
        (
            vec![drafted("D-1", 1, &paid)],
            mark(irreversible, Person::Driver),
            format!("draft 1 made D-1 irreversible {changes}. {undone}. It is open. {ask}"),
        ),
        (
            vec![easy(), rated],
            mark(irreversible, Person::User),
            format!(
                "the judge of draft 1 made D-1 irreversible {changes}. {undone}. It is open. {by_user}"
            ),
        ),
    ] {
        let state = decision_after(events);
        assert_eq!(why(&state, &second), expected);
    }
}

/// Flow 2 §8: `raised` and `open` take a new draft, from both people.
#[test]
fn the_refusal_of_a_redraft_names_what_ends_the_hold_or_the_default() {
    // The driver waits for the first draft (`tests/redraft.rs`).
    let raised = decision_after(vec![]);
    assert_eq!(raised.admit(&redraft_by(Person::User)), Ok(()));
    let taken = [
        vec![failed_drafter(1)],
        vec![easy()],
        vec![easy(), redraft("D-1")],
        vec![easy(), fundamental()],
        [default_of_a(), vec![fundamental()]].concat(),
    ];
    for events in taken {
        let state = decision_after(events);
        for by in [Person::User, Person::Driver] {
            assert_eq!(state.admit(&redraft_by(by)), Ok(()));
        }
    }

    let held = held(decision_after(vec![easy()]));
    let default = decision_after(default_of_a());
    assert_eq!(
        [
            why(&held, &redraft_by(Person::User)),
            why(&default, &redraft_by(Person::Driver)),
        ],
        [
            "D-1 waits for T-9, so no new draft can be ordered. D-1 is the driver's decision. A new \
             draft is ordered when T-9 is done. To answer it before that, run `core decision answer \
             D-1 --draft 1 --option <option>`",
            "no new draft of D-1 can be ordered while its default applies: option \"A\" is the \
             default of D-1 and applies now. D-1 is the driver's decision. To keep it, run `core \
             decision answer D-1 --draft 1 --option A`. To stop it and give the decision to the \
             user, run `core decision mark-fundamental D-1 --reason <why>`",
        ]
    );
}

/// F2-J33: a flag changes nothing but the record.
#[test]
fn the_refusal_of_a_flag_names_an_unknown_judgment_or_the_first_flag() {
    let verdict = judged(3, "D-1", 1, Agreement::Agree, Some(Rating::Easy));
    let mut state = decision_after(vec![easy(), verdict]);
    let before = state.clone();
    let first = flagged(3, "it is not easy");
    assert_eq!(state.admit(&first), Ok(()));
    assert_eq!(
        why(&state, &flagged(4, "x")),
        "unknown judgment V-4: the core has no judgment with this id"
    );

    state.apply(&Event {
        seq: before.last_seq + 1,
        recorded_at: before.now,
        actor: Actor::User,
        idem_key: None,
        body: first,
    });

    assert_eq!(
        why(&state, &flagged(3, "x")),
        "the user flagged V-3 already, and the first flag stands. `core judgment show V-3` prints it"
    );
    let unflagged = State {
        judgment_flags: before.judgment_flags.clone(),
        last_seq: before.last_seq,
        ..state
    };
    assert_eq!(unflagged, before);
}

/// What a mark and a redraft answer.
#[test]
fn a_decision_says_where_it_stands_and_what_the_person_can_do() {
    let running = EventBody::TaskStateChanged(TaskStateChanged {
        task_id: TaskId(3),
        from: queued(None),
        to: TaskState::Running,
        cause: TransitionCause::Dispatch,
    });
    let rows = || vec![needs_it(1), needs_it(2), needs_it(3), running.clone()];
    let suspended = || [default_of_a(), rows(), vec![fundamental()]].concat();
    let standing = |state: &State, by| state.standing(&"D-1".into(), by);
    let direction = "D-1 is the user's decision, because it sets the direction (fundamental)";
    let was = "Option \"A\" was the default of D-1, and it waits for the user's answer";
    let tasks = "Not started before the answer: T-1, T-2. Running already, and not stopped: T-3";
    let not_rated = |draft_no, how: &str| {
        format!("D-1 is not rated yet: the drafter of draft {draft_no} {how}")
    };
    let writes = "has not finished, and what it finds can still make this the user's decision";

    for (state, by, expected) in [
        (
            decision_after(suspended()),
            Person::Driver,
            format!(
                "{direction}. {was}. It is open. {tasks}. To keep option \"A\", ask the user to run \
                 `core decision answer D-1 --draft 1 --option A` with the user's own token. To \
                 choose another one later, leave D-1 open"
            ),
        ),
        (
            held(decision_after(suspended())),
            Person::User,
            format!(
                "{direction}. {was}. It is held until T-9 has ended. {tasks}. To keep option \"A\", \
                 run `core decision answer D-1 --draft 1 --option A`. To choose another one later, \
                 leave D-1 open"
            ),
        ),
        (
            decision_after(vec![fundamental()]),
            Person::Driver,
            format!(
                "{direction}. It is raised, with no draft yet. It can be answered once its draft is \
                 written"
            ),
        ),
        (
            decision_after(vec![failed_drafter(1)]),
            Person::Driver,
            format!(
                "{}. It is raised, with no draft yet. To order a new draft, run `core decision \
                 redraft D-1`",
                not_rated(1, "failed, and only a new draft can rate it")
            ),
        ),
        (
            decision_after(vec![easy(), needs_it(1), redraft("D-1")]),
            Person::User,
            format!(
                "{}. It is open. Not started before the answer: T-1. To answer it, run `core \
                 decision answer D-1 --draft 1 --option <option>`",
                not_rated(2, writes)
            ),
        ),
        (
            decision_after([default_of_a(), vec![needs_it(1)]].concat()),
            Person::Driver,
            "D-1 is the driver's decision. Option \"A\" is the default of D-1 and applies now. It is \
             defaulted. To keep option \"A\", run `core decision answer D-1 --draft 1 --option A`. To \
             choose another one later, leave D-1 open"
                .to_owned(),
        ),
        (
            decision_after(vec![easy(), answered("D-1", 1, "A", Person::User)]),
            Person::Driver,
            "D-1 is closed: option \"A\" is its answer. D-1 is the driver's decision. A closed \
             decision never changes. If the work must go another way, add a task for it with `core \
             task add`"
                .to_owned(),
        ),
    ] {
        assert_eq!(standing(&state, by), expected);
    }
}
