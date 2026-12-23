//! The text of a refused result is a recorded decision
//! (`result.refused.reason`), and replay recomputes it. So the text for a
//! payload must never change, whatever kinds, variants and private type
//! names the code has later. The worker texts below are the ones the code
//! of 044e0be gave. A test that fails here means stored logs would diverge:
//! keep the old text, do not update the literal.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;
use common::*;
use fc_domain::result::{parse_review_result, parse_worker_result};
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
