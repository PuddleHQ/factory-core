//! The `claude -p` stream parser and the end-of-run verdict, against the
//! scrubbed claude 2.1.326 fixtures and the documented shapes.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fc_daemon::stream::{Out, StreamParser, Verdict, epoch_ts, verdict};
use fc_proto::hostlink::v1::{
    ApiError, Cause, LimitError, SessionInit, ToolResult, ToolUse, Totals, Turn, UsageSample,
    runtime_event::Kind, usage_sample::Source,
};
use serde_json::json;

const NOW_S: u64 = 1_797_780_000;

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(NOW_S)
}

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn parse(fixture: &str) -> (StreamParser, Vec<Out>) {
    let path = format!("{}/tests/fixtures/{fixture}", env!("CARGO_MANIFEST_DIR"));
    let mut p = StreamParser::default();
    let outs = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .flat_map(|l| p.feed(l, now()))
        .collect();
    (p, outs)
}

fn ev(job_seq: u64, kind: Kind) -> Out {
    Out::Event { job_seq, kind }
}

fn turn(turn_no: u32, input: u64, output: u64, read: u64, write: u64) -> Kind {
    Kind::Turn(Turn {
        turn_no,
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: read,
        cache_write_tokens: write,
        context_tokens: input + read + write,
    })
}

fn tool_use(name: &str, id: &str) -> Kind {
    Kind::ToolUse(ToolUse {
        tool: name.into(),
        tool_use_id: id.into(),
    })
}

fn tool_result(id: &str) -> Kind {
    Kind::ToolResult(ToolResult {
        tool_use_id: id.into(),
    })
}

fn fixture_sample() -> Out {
    Out::Usage(UsageSample {
        five_h_pct: 1.0,
        seven_d_pct: 59.0,
        five_h_resets_at: Some(epoch_ts(1_797_790_800)),
        seven_d_resets_at: Some(epoch_ts(1_797_955_200)),
        sampled_at: Some(now().into()),
        source: Source::JobStream as i32,
        ..UsageSample::default()
    })
}

#[test]
fn a_successful_run_normalises_to_init_turns_tools_and_one_sample() {
    let (p, outs) = parse("fx1-basic.jsonl");
    let init = Kind::Init(SessionInit {
        session_ref: "28b555d3-7c8b-4c34-8210-a5a7033dd746".into(),
        model: "claude-haiku-5-5".into(),
        tools: outs
            .iter()
            .find_map(|o| match o {
                Out::Event {
                    kind: Kind::Init(i),
                    ..
                } => Some(i.tools.clone()),
                Out::Event { .. } | Out::Usage(_) => None,
            })
            .unwrap(),
    });
    assert_eq!(
        outs,
        vec![
            ev(0, init),
            ev(1, turn(1, 2, 16, 0, 31434)),
            ev(1, tool_use("Bash", "toolu_015sdRH8k8B22hb9K6Nvkv9Z")),
            fixture_sample(),
            ev(3, tool_result("toolu_015sdRH8k8B22hb9K6Nvkv9Z")),
            ev(4, turn(2, 2, 24, 31434, 112)),
            ev(
                4,
                tool_use("StructuredOutput", "toolu_01H9zNsQyGKB7mLB8BpEuPch")
            ),
            ev(5, tool_result("toolu_01H9zNsQyGKB7mLB8BpEuPch")),
        ]
    );
    assert_eq!(
        p.result.as_ref().unwrap().totals,
        Totals {
            turns: 3,
            input_tokens: 4,
            output_tokens: 157,
            cache_read_tokens: 31434,
            cache_write_tokens: 31546,
            cost_usd_estimate: 0.006_702_44,
        }
    );
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Valid {
            payload: json!({"outcome": "finish", "note": "hello"})
        }
    );
}

#[test]
fn usage_repeated_across_events_of_one_message_id_counts_once() {
    let (p, outs) = parse("fx2-schema-invalid.jsonl");
    let turns: Vec<u32> = outs
        .iter()
        .filter_map(|o| match o {
            Out::Event {
                kind: Kind::Turn(t),
                ..
            } => Some(t.turn_no),
            Out::Event { .. } | Out::Usage(_) => None,
        })
        .collect();
    // 9 assistant events, 5 message ids.
    assert_eq!(turns, vec![1, 2, 3, 4, 5]);
    assert_eq!(p.context_tokens, 2 + 32989 + 188);
}

#[test]
fn a_result_without_structured_output_is_resumed_once_then_invalid() {
    let (p, _) = parse("fx2-schema-invalid.jsonl");
    let errors = vec!["the run ended `success` without structured_output".to_owned()];
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Resume {
            errors: errors.clone(),
            context_tokens: 33179
        }
    );
    // The resume run ends the same way: invalid, with its own errors.
    assert_eq!(
        verdict(&p, None, Some(&["the first run's".to_owned()]), 100_000),
        Verdict::Death {
            cause: Cause::InvalidResult,
            limit_reset_at: None,
            errors: errors.clone()
        }
    );
    // A session at or over RESULT_RESUME_MAX_TOKENS is not resumed.
    assert_eq!(
        verdict(&p, None, None, 33179),
        Verdict::Death {
            cause: Cause::InvalidResult,
            limit_reset_at: None,
            errors
        }
    );
}

#[test]
fn max_turns_dies_budget_exceeded_without_a_resume() {
    let (p, _) = parse("fx6-maxturns.jsonl");
    assert_eq!(
        p.result.as_ref().unwrap().errors,
        vec!["Reached maximum number of turns (1)".to_owned()]
    );
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Death {
            cause: Cause::BudgetExceeded,
            limit_reset_at: None,
            errors: vec![]
        }
    );
}

#[test]
fn a_resume_that_runs_out_of_turns_is_invalid_with_the_first_runs_errors() {
    let (p, _) = parse("fx6-maxturns.jsonl");
    let first_errors = vec!["the run ended `success` without structured_output".to_owned()];

    assert_eq!(
        verdict(&p, None, Some(&first_errors), 100_000),
        Verdict::Death {
            cause: Cause::InvalidResult,
            limit_reset_at: None,
            errors: first_errors.clone()
        }
    );
}

#[test]
fn a_sigterm_run_has_no_result_and_takes_the_ordered_cause() {
    let (p, _) = parse("fx5-sigterm.jsonl");
    assert_eq!(p.result, None);
    assert_eq!(
        verdict(&p, Some(Cause::Cancelled), None, 100_000),
        Verdict::Death {
            cause: Cause::Cancelled,
            limit_reset_at: None,
            errors: vec![]
        }
    );
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Death {
            cause: Cause::Unknown,
            limit_reset_at: None,
            errors: vec![]
        }
    );
}

#[test]
fn a_rejected_window_is_a_sample_and_a_limit_error() {
    let line = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "unifiedWindows": {
        "five_hour": {"utilization": 1.0, "resetsAt": 1_797_790_800u64, "status": "rejected"},
        "seven_day": {"utilization": 0.5, "resetsAt": 1_797_955_200u64, "status": "allowed_warning"}}}});
    let mut p = StreamParser::default();
    let outs = p.feed(&line.to_string(), now());
    let limit = LimitError {
        window: "five_hour".into(),
        reset_at: Some(epoch_ts(1_797_790_800)),
    };
    assert_eq!(outs.len(), 2);
    let Out::Usage(s) = &outs[0] else {
        panic!("not a usage sample: {:?}", outs[0]);
    };
    assert_eq!((s.five_h_pct, s.seven_d_pct), (100.0, 50.0));
    assert_eq!(outs[1], ev(0, Kind::LimitError(limit)));
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Death {
            cause: Cause::Usage,
            limit_reset_at: Some(epoch_ts(1_797_790_800)),
            errors: vec![]
        }
    );
}

#[test]
fn a_rate_limit_event_without_both_windows_yields_nothing() {
    let line = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "utilization": 0.2,
        "unifiedWindows": {"five_hour": {"utilization": 0.2, "resetsAt": 1, "status": "allowed"}}}});
    assert_eq!(
        StreamParser::default().feed(&line.to_string(), now()),
        vec![]
    );
}

#[test]
fn api_retry_with_usage_limit_is_a_limit_error_and_without_it_an_api_error() {
    // The documented shape (headless docs, 2026-12-20); no fixture yet (G33).
    let waiting = json!({"type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 300,
        "retry_delay_ms": 60000, "error_status": 429, "error": "rate_limit",
        "usage_limit": {"resets_at": 1_797_955_200u64, "rate_limit_type": "seven_day"}});
    let overloaded = json!({"type": "system", "subtype": "api_retry", "attempt": 2, "max_retries": 10,
        "retry_delay_ms": 1000, "error_status": 529, "error": "overloaded"});
    let mut p = StreamParser::default();
    let limit = LimitError {
        window: "seven_day".into(),
        reset_at: Some(epoch_ts(1_797_955_200)),
    };
    assert_eq!(
        p.feed(&waiting.to_string(), now()),
        vec![ev(0, Kind::LimitError(limit))]
    );
    assert_eq!(
        p.feed(&overloaded.to_string(), now()),
        vec![ev(
            1,
            Kind::ApiError(ApiError {
                r#type: "overloaded".into(),
                status: 529
            })
        )]
    );
}

#[test]
fn a_kill_reason_maps_to_its_cause() {
    use fc_daemon::stream::cause_of_kill_reason as c;
    let got: Vec<Cause> = [
        "core-restart",
        "cancelled",
        "superseded",
        "budget-exceeded",
        "usage-limit",
        "hung-idle",
        "hung-wall",
        "x",
    ]
    .into_iter()
    .map(c)
    .collect();
    assert_eq!(
        got,
        vec![
            Cause::CoreRestart,
            Cause::Cancelled,
            Cause::Cancelled,
            Cause::BudgetExceeded,
            Cause::Usage,
            Cause::Unknown,
            Cause::Unknown,
            Cause::Unknown
        ]
    );
}

#[test]
fn a_reset_time_in_epoch_seconds_becomes_that_wire_timestamp() {
    assert_eq!(
        epoch_ts(1_797_790_800),
        prost_types::Timestamp {
            seconds: 1_797_790_800,
            nanos: 0,
        }
    );
}

/// A run of the session `s1` that ended with `payload` as its result.
fn ended_with(payload: &serde_json::Value) -> StreamParser {
    let mut p = StreamParser::default();
    p.feed(
        &json!({"type": "system", "subtype": "init", "session_id": "s1"}).to_string(),
        now(),
    );
    p.feed(
        &json!({"type": "result", "subtype": "success", "structured_output": payload}).to_string(),
        now(),
    );
    p
}

/// A run takes a turn after its result when a command that it started in the
/// background ends, and that turn has a result of its own.
#[test]
fn the_last_result_with_an_output_is_the_result_of_the_run() {
    let outcome = |outcome: &str| json!({ "outcome": outcome });
    let none = serde_json::Value::Null;
    for (first, second, wanted) in [
        (outcome("finish"), outcome("checkpoint"), "checkpoint"),
        (none.clone(), outcome("checkpoint"), "checkpoint"),
        (outcome("finish"), none, "finish"),
    ] {
        let mut p = ended_with(&first);
        p.feed(&result_line(&second), now());
        assert_eq!(
            verdict(&p, None, None, 100_000),
            Verdict::Valid {
                payload: outcome(wanted)
            }
        );
    }
}

/// Flow 5 §8.2: the daemon ended the run at its result.
#[test]
fn no_result_after_the_end_of_the_run_replaces_one_with_an_output() {
    let outcome = |outcome: &str| json!({ "outcome": outcome });
    for (first, wanted) in [
        (outcome("finish"), "finish"),
        (serde_json::Value::Null, "checkpoint"),
    ] {
        let mut p = ended_with(&first);
        p.closed = true;
        p.feed(&result_line(&outcome("checkpoint")), now());
        assert_eq!(
            verdict(&p, None, None, 100_000),
            Verdict::Valid {
                payload: outcome(wanted)
            }
        );
    }
}

fn result_line(output: &serde_json::Value) -> String {
    json!({"type": "result", "subtype": "success", "structured_output": output}).to_string()
}

#[test]
fn a_result_of_exactly_the_most_bytes_a_message_carries_is_valid() {
    let payload = json!("x".repeat(983_038));
    assert_eq!(payload.to_string().len(), 983_040);
    assert_eq!(
        verdict(&ended_with(&payload), None, None, 100_000),
        Verdict::Valid { payload }
    );
}

/// F5-J90: the run is asked once more, as for a result that is too large.
#[test]
fn a_result_nested_too_deep_is_resumed_once_with_both_depths() {
    let nested = |levels: usize| -> serde_json::Value {
        serde_json::from_str(&(["[".repeat(levels), "]".repeat(levels)].concat())).unwrap()
    };
    assert_eq!(
        verdict(&ended_with(&nested(64)), None, None, 100_000),
        Verdict::Valid {
            payload: nested(64)
        }
    );
    let errors = vec![
        "the result is nested 65 levels deep, and JSON of at most 64 levels is carried: submit a \
         flatter one"
            .to_owned(),
    ];
    assert_eq!(
        verdict(&ended_with(&nested(65)), None, None, 100_000),
        Verdict::Resume {
            errors,
            context_tokens: 0
        }
    );
}

/// F5-J53: the run is asked once more, and the answer to that is final.
#[test]
fn a_result_one_byte_too_large_is_resumed_once_with_both_sizes_then_invalid() {
    let p = ended_with(&json!("x".repeat(983_039)));
    let errors = vec![
        "the result is 983041 bytes, and one of at most 983040 bytes is carried: submit a shorter one"
            .to_owned(),
    ];
    assert_eq!(
        verdict(&p, None, None, 100_000),
        Verdict::Resume {
            errors: errors.clone(),
            context_tokens: 0
        }
    );
    let invalid = Verdict::Death {
        cause: Cause::InvalidResult,
        limit_reset_at: None,
        errors,
    };
    assert_eq!(
        verdict(&p, None, Some(&["the first run's".to_owned()]), 100_000),
        invalid
    );
    // A session at RESULT_RESUME_MAX_TOKENS is not resumed.
    assert_eq!(verdict(&p, None, None, 0), invalid);
}
