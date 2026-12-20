//! The brief: the ops of a `brief_update` call, and a result's `brief_final`.

use fc_domain::brief::{Brief, BriefDecision, BriefFinal, BriefProgress, Claim, DeadEnd};
use fc_domain::model::{BriefOp, BriefOpKind};
use fc_domain::result::parse_worker_result;
use fc_domain::*;
use serde_json::{Value, json};

const TS: Timestamp = Timestamp(1_797_000_000_000);

fn op(op: BriefOpKind, field: &str, value: Value) -> BriefOp {
    BriefOp {
        op,
        field: field.into(),
        value,
    }
}

fn claim(text: &str) -> Claim {
    Claim {
        claim: text.into(),
        command: "cargo test".into(),
    }
}

#[test]
fn every_job_written_field_takes_its_op() {
    use BriefOpKind::{Append, Replace, Set};
    let mut brief = Brief {
        target_dirs: vec!["old".into()],
        open_questions: vec!["old?".into()],
        ..Brief::default()
    };
    let ops = [
        op(Replace, "target_dirs", json!(["src", "tests"])),
        op(Append, "done", json!("wrote the parser")),
        op(
            Append,
            "decisions",
            json!({"chose": "a", "rejected": "b", "why": "simpler"}),
        ),
        op(
            Append,
            "dead_ends",
            json!({"tried": "regex", "evidence": "too slow"}),
        ),
        op(Set, "state.notes", json!("halfway")),
        op(
            Append,
            "verified",
            json!({"claim": "it parses", "command": "cargo test"}),
        ),
        op(
            Append,
            "assumed",
            json!({"claim": "input is utf-8", "command": "cargo test"}),
        ),
        op(Replace, "open_questions", json!(["which format?"])),
        op(Set, "next_step", json!("wire it up")),
    ];

    brief.update(&ops, TS).unwrap();

    assert_eq!(
        brief,
        Brief {
            updated_at: Some(TS),
            target_dirs: vec!["src".into(), "tests".into()],
            done: vec!["wrote the parser".into()],
            decisions: vec![BriefDecision {
                chose: "a".into(),
                rejected: "b".into(),
                why: "simpler".into(),
            }],
            dead_ends: vec![DeadEnd {
                tried: "regex".into(),
                evidence: "too slow".into(),
            }],
            state: BriefProgress {
                notes: "halfway".into(),
                ..BriefProgress::default()
            },
            verified: vec![claim("it parses")],
            assumed: vec![claim("input is utf-8")],
            open_questions: vec!["which format?".into()],
            next_step: "wire it up".into(),
            ..Brief::default()
        }
    );
}

#[test]
fn a_call_with_one_bad_op_applies_none_and_names_every_error() {
    let mut brief = Brief::default();
    let ops = [
        op(BriefOpKind::Append, "done", json!("kept out")),
        op(BriefOpKind::Set, "done", json!("x")),
        op(BriefOpKind::Set, "next_step", json!(3)),
    ];

    let errors = brief.update(&ops, TS).unwrap_err();

    assert_eq!(
        errors,
        vec![
            "done: no Set op on this field".to_owned(),
            "next_step: invalid type: integer `3`, expected a string".to_owned(),
        ]
    );
    assert_eq!(brief, Brief::default());
}

#[test]
fn a_brief_final_finishes_the_brief() {
    let mut brief = Brief {
        done: vec!["first".into()],
        open_questions: vec!["stale?".into()],
        ..Brief::default()
    };

    brief.merge_final(&BriefFinal {
        finished: "all of it".into(),
        done: vec!["second".into()],
        verified: vec![claim("tests pass")],
        assumed: vec![claim("ci is green")],
        decisions: vec![],
        dead_ends: vec![DeadEnd {
            tried: "x".into(),
            evidence: "y".into(),
        }],
        open_questions: vec![],
        next_step: "none".into(),
    });

    assert_eq!(
        brief,
        Brief {
            finished: Some("all of it".into()),
            done: vec!["first".into(), "second".into()],
            verified: vec![claim("tests pass")],
            assumed: vec![claim("ci is green")],
            dead_ends: vec![DeadEnd {
                tried: "x".into(),
                evidence: "y".into(),
            }],
            next_step: "none".into(),
            ..Brief::default()
        }
    );
}

#[test]
fn a_result_of_another_schema_is_refused() {
    let payload = json!({
        "schema": "worker/2",
        "kind": "worker",
        "payload": {"outcome": "finish"},
        "brief_final": {
            "finished": "f", "done": [], "verified": [], "decisions": [],
            "dead_ends": [], "next_step": "n"
        }
    });

    assert_eq!(
        parse_worker_result(&payload),
        Err("schema \"worker/2\", expected \"worker/1\"".into())
    );
}
