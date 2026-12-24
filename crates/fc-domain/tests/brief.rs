//! The brief: the ops of a `brief_update` call, and a result's `brief_final`.

mod common;
use common::{Sim, config};
use fc_domain::brief::{
    Brief, BriefDecision, BriefFinal, BriefProgress, Claim, DeadEnd, LastFailure,
};
use fc_domain::model::{BriefOp, BriefOpKind};
use fc_domain::payload::{BriefUpdateRefused, BriefUpdated};
use fc_domain::replay::fold;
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

    brief.update(&ops, TS, knobs::BRIEF_MAX_BYTES).unwrap();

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

    let errors = brief.update(&ops, TS, knobs::BRIEF_MAX_BYTES).unwrap_err();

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

    brief.merge_final(
        &BriefFinal {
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
        },
        knobs::BRIEF_MAX_BYTES,
    );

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

/// Issue 59: 17 updates of about 1 MiB each were accepted, and the next
/// `Assign` was over what a daemon reads.
#[test]
fn an_update_that_makes_the_brief_too_long_is_refused_and_the_run_reads_why() {
    let mut sim = Sim::running().0;
    let at = sim.current(1);
    let mut update = |field: &str, kind, value: String| {
        sim.input(EventBody::BriefUpdated(BriefUpdated {
            host_id: "h1".into(),
            at,
            brief_key: "T-1".into(),
            request_id: "req".into(),
            ops: vec![op(kind, field, json!(value))],
            ts_host: TS,
        }))
    };
    let refused = |bytes: usize| {
        [EventBody::BriefUpdateRefused(BriefUpdateRefused {
            at,
            brief_key: "T-1".into(),
            request_id: "req".into(),
            errors: vec![format!(
                "the brief would be {bytes} bytes long, and one of at most 256000 is kept: append \
                 less, or first replace `state.notes`, `next_step`, `open_questions` or \
                 `target_dirs` with something shorter"
            )],
        })]
    };
    let mebibyte = || "x".repeat(1024 * 1024);

    for _ in 0..17 {
        assert_eq!(
            update("done", BriefOpKind::Append, mebibyte()),
            refused(1_048_937)
        );
    }
    let fills = "x".repeat(255_649);
    assert_eq!(update("next_step", BriefOpKind::Set, fills.clone()), []);
    assert_eq!(
        update("next_step", BriefOpKind::Set, format!("{fills}x")),
        refused(256_001)
    );
    assert_eq!(update("next_step", BriefOpKind::Set, "test".into()), []);
    assert_eq!(update("done", BriefOpKind::Append, "parser".into()), []);

    let brief = &sim.state.tasks[&TaskId(1)].brief;
    assert_eq!(
        (brief.next_step.as_str(), brief.done.as_slice()),
        ("test", ["parser".to_owned()].as_slice())
    );
    sim.assert_replays();
}

/// A job cannot make the fields that the core stamps shorter, so they do not
/// count. Its notes do, which stand beside two of them.
#[test]
fn only_what_a_job_writes_counts_for_the_length_of_its_brief() {
    let mut brief = Brief {
        started_at: Some(TS),
        worktree: Some("w".repeat(300_000)),
        branch: Some("b".repeat(300_000)),
        state: BriefProgress {
            head_sha: Some("beef".into()),
            ..BriefProgress::default()
        },
        last_failure: Some(LastFailure {
            kind: "invalid-result".into(),
            schema_errors: vec!["e".repeat(300_000)],
        }),
        ..Brief::default()
    };
    let mut note = |bytes| {
        let notes = json!("x".repeat(bytes));
        brief.update(
            &[op(BriefOpKind::Set, "state.notes", notes)],
            TS,
            knobs::BRIEF_MAX_BYTES,
        )
    };

    assert_eq!(note(255_649), Ok(()));
    assert_eq!(
        note(255_650),
        Err(vec![
            "the brief would be 256001 bytes long, and one of at most 256000 is kept: append less, \
             or first replace `state.notes`, `next_step`, `open_questions` or `target_dirs` with \
             something shorter"
                .to_owned()
        ])
    );
}

/// A paid run is not thrown away for it, and the next one goes on from what it
/// left. Before, the old `next_step` stayed in force.
#[test]
fn a_brief_final_that_makes_the_brief_too_long_leaves_out_the_lists_that_it_adds_to() {
    let last = |done: usize| BriefFinal {
        finished: "half of it".into(),
        done: vec!["x".repeat(done)],
        verified: vec![claim("it parses")],
        assumed: vec![claim("ci is green")],
        decisions: vec![],
        dead_ends: vec![],
        open_questions: vec!["which format?".into()],
        next_step: "wire it up".into(),
    };
    let before = Brief {
        next_step: "write the parser".into(),
        done: vec!["the lexer".into()],
        open_questions: vec!["which lexer?".into()],
        ..Brief::default()
    };
    let (mut whole, mut short) = (before.clone(), before.clone());

    whole.merge_final(&last(255_433), knobs::BRIEF_MAX_BYTES);
    short.merge_final(&last(255_434), knobs::BRIEF_MAX_BYTES);

    assert_eq!(whole.finished.as_deref(), Some("half of it"));
    assert_eq!((whole.done.len(), whole.verified.len()), (2, 1));
    assert_eq!(
        short,
        Brief {
            finished: Some(
                "half of it\n\nThe lists of this `brief_final` are left out: the brief would be \
                 256001 bytes long, and one of at most 256000 is kept."
                    .into()
            ),
            next_step: "wire it up".into(),
            open_questions: vec!["which format?".into()],
            ..before
        }
    );
}

/// No text of a result makes the brief grow without a bound.
#[test]
fn the_texts_of_a_brief_final_that_is_too_long_are_cut() {
    let mut brief = Brief::default();
    let mut questions = vec!["q".repeat(15_992); 2];
    questions.push(String::new());

    brief.merge_final(
        &BriefFinal {
            finished: "f".repeat(32_000),
            done: vec![],
            verified: vec![],
            assumed: vec![],
            decisions: vec![],
            dead_ends: vec![],
            open_questions: questions,
            next_step: format!("{}é{}", "n".repeat(31_999), "n".repeat(300_000)),
        },
        knobs::BRIEF_MAX_BYTES,
    );

    assert_eq!(brief.open_questions, vec!["q".repeat(15_992); 2]);
    assert_eq!(
        brief.next_step,
        format!("{} [300002 of 332001 bytes cut]", "n".repeat(31_999))
    );
    let finished = brief.finished.unwrap();
    assert!(finished.starts_with(&format!("{}\n\nThe lists", "f".repeat(32_000))));
    assert!(
        finished.ends_with(" is kept. Open questions left out for their length: 1 of 3."),
        "{}",
        &finished[32_000..]
    );
}

/// The limit came with rules version 27. What an older core accepted stays, or
/// the next run would not read it.
#[test]
fn a_brief_from_before_the_limit_is_rebuilt_in_full_and_can_get_shorter() {
    let (mut sim, at) = Sim::running();
    let set = |bytes: usize| {
        EventBody::BriefUpdated(BriefUpdated {
            host_id: "h1".into(),
            at,
            brief_key: "T-1".into(),
            request_id: "req".into(),
            ops: vec![op(BriefOpKind::Set, "next_step", json!("x".repeat(bytes)))],
            ts_host: TS,
        })
    };
    let mut log = sim.log.clone();
    for event in &mut log {
        if let EventBody::CoreBooted(booted) = &mut event.body {
            booted.rules_version = 26;
        }
    }
    let last = log.last().unwrap().clone();
    log.push(Event {
        seq: last.seq + 1,
        body: set(300_000),
        ..last
    });

    let rebuilt = fold(&log);
    sim.state = rebuilt.clone();
    sim.log = log;
    sim.boot(config(None));
    let longer = sim.input(set(300_001));
    let as_long = sim.input(set(300_000));
    let shorter = sim.input(set(299_999));

    assert_eq!(rebuilt.tasks[&TaskId(1)].brief.next_step.len(), 300_000);
    assert_eq!(rebuilt.brief_refusals, []);
    assert!(matches!(longer[..], [EventBody::BriefUpdateRefused(_)]));
    assert_eq!((as_long, shorter), (vec![], vec![]));
    assert_eq!(sim.state.tasks[&TaskId(1)].brief.next_step.len(), 299_999);
}
