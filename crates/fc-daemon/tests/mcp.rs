//! The daemon-local MCP server (flow 5 §3.11): the stdio protocol, the
//! local checks, the wait for the core's verdict, and a runtime calling
//! `brief_update` through a real daemon.

mod common;

use common::*;
use fc_daemon::mcp::{Answer, Call, Desk, answer, handle, parse_ops};
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{BriefOp, BriefUpdateReply, brief_op, core_msg, daemon_msg::Body};
use serde_json::{Value, json};

#[test]
fn the_server_answers_initialize_and_lists_brief_update() {
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}}});
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let never = |_: &Value| -> Answer { unreachable!("no tool call") };

    let on_init = handle(&init, never).unwrap();
    let on_list = handle(&list, never).unwrap();

    assert_eq!(on_init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(on_init["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(on_init["result"]["serverInfo"]["name"], "factory");
    let names: Vec<&str> = on_list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["brief_update"]);
    assert_eq!(handle(&note, never), None);
}

#[test]
fn a_tool_call_carries_the_ops_and_returns_the_answer_as_text() {
    let call = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "brief_update", "arguments": {"ops": [{"op": "set", "field": "next_step", "value": "x"}]}}});

    let mut seen = Value::Null;
    let refused = handle(&call, |ops| {
        seen = ops.clone();
        Answer::Refused {
            errors: vec!["unknown field next".into()],
        }
    })
    .unwrap();
    let pending = handle(&call, |_| Answer::Pending).unwrap();

    assert_eq!(
        seen,
        json!([{"op": "set", "field": "next_step", "value": "x"}])
    );
    assert_eq!(
        refused,
        json!({"jsonrpc": "2.0", "id": 7, "result": {
            "content": [{"type": "text", "text": "refused: unknown field next"}], "isError": true}})
    );
    assert_eq!(pending["result"]["content"][0]["text"], "accepted, pending");
}

/// A line that got no reply held its run until the wall clock, up to 3 h.
#[test]
fn a_line_that_cannot_be_read_is_answered_with_an_error_and_its_id() {
    let request = |value: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","method":"tools/call","params":{{"name":"brief_update","arguments":{{"ops":[{{"op":"set","field":"next_step","value":{value}}}]}}}},"id":7}}"#
        )
    };
    let nested = |levels| ["[".repeat(levels), "]".repeat(levels)].concat();
    let ask = |line: &str| {
        answer(line, |ops| match parse_ops(ops) {
            Ok(_) => Answer::Pending,
            Err(errors) => Answer::Refused { errors },
        })
    };
    let error = |id: Value, message: &str| {
        Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32700, "message": message}}))
    };
    let refused = |text: &str| {
        Some(json!({"jsonrpc": "2.0", "id": 7, "result": {
            "content": [{"type": "text", "text": text}], "isError": true}}))
    };

    assert_eq!(
        ask(&request(&nested(122))),
        refused(
            "refused: ops[0].value is nested 122 levels deep, and JSON of at most 64 levels is carried"
        )
    );
    for levels in [123, 100_000] {
        assert_eq!(
            ask(&request(&nested(levels))),
            error(
                json!(7),
                &format!(
                    "the request is nested {} levels deep, and JSON of at most 64 levels is carried",
                    levels + 5
                )
            )
        );
    }
    assert_eq!(
        ask(&request("1e999")),
        error(
            json!(7),
            "the request cannot be read: number out of range at line 1 column 136"
        )
    );
    assert_eq!(ask(&request("1e999").replace(",\"id\":7", "")), None);
}

#[test]
fn ops_are_checked_for_shape_before_they_are_spooled() {
    let ok = parse_ops(&json!([
        {"op": "append", "field": "done", "value": "wrote the parser"},
        {"op": "replace", "field": "target_dirs", "value": ["src/"]}
    ]));
    let bad = parse_ops(&json!([
        {"op": "delete", "field": "done", "value": 1},
        {"op": "set", "value": 1},
        {"op": "set", "field": "next_step"}
    ]));

    assert_eq!(
        ok,
        Ok(vec![
            BriefOp {
                op: brief_op::Op::Append as i32,
                field: "done".into(),
                value_json: r#""wrote the parser""#.into(),
            },
            BriefOp {
                op: brief_op::Op::Replace as i32,
                field: "target_dirs".into(),
                value_json: r#"["src/"]"#.into(),
            },
        ])
    );
    assert_eq!(
        bad,
        Err(vec![
            r#"ops[0].op must be set, append or replace, not Some("delete")"#.to_owned(),
            "ops[1].field must be a non-empty string".to_owned(),
            "ops[2].value is missing".to_owned(),
        ])
    );
    let nested = |levels: usize| -> Value {
        serde_json::from_str(&(["[".repeat(levels), "]".repeat(levels)].concat())).unwrap()
    };
    let of_depth =
        |levels| parse_ops(&json!([{"op": "set", "field": "f", "value": nested(levels)}]));
    assert_eq!(of_depth(64).map(|ops| ops.len()), Ok(1));
    assert_eq!(
        of_depth(65),
        Err(vec![
            "ops[0].value is nested 65 levels deep, and JSON of at most 64 levels is carried"
                .to_owned()
        ])
    );
    assert_eq!(
        parse_ops(&json!([])),
        Err(vec!["ops must be a non-empty array".to_owned()])
    );
}

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn desk(dir: &std::path::Path) -> (Desk, Outbox) {
    let outbox = Outbox::new(Spool::open(&dir.join("spool"), "boot-a").unwrap());
    (Desk::new(outbox.clone(), "boot-a"), outbox)
}

fn call() -> Call {
    Call {
        job_id: "J-1".into(),
        attempt: 1,
        ops: json!([{"op": "set", "field": "next_step", "value": "run the tests"}]),
    }
}

#[tokio::test(start_paused = true)]
async fn with_no_verdict_from_the_core_the_call_is_spooled_and_answered_pending() {
    let dir = tempfile::tempdir().unwrap();
    let (desk, outbox) = desk(dir.path());

    let answer = desk.call(call(), true).await;

    assert_eq!(answer, Answer::Pending);
    let spooled: Vec<Body> = outbox
        .spool()
        .after(&|_| 0)
        .into_iter()
        .filter_map(|m| m.body)
        .collect();
    assert_eq!(spooled.len(), 1);
    let Body::BriefUpdate(update) = &spooled[0] else {
        panic!("{spooled:?}")
    };
    assert_eq!(
        (
            update.job_id.as_str(),
            update.attempt,
            update.request_id.as_str()
        ),
        ("J-1", 1, "boot-a-1")
    );
}

#[tokio::test]
async fn a_call_for_an_attempt_this_daemon_does_not_run_is_refused_without_spooling() {
    let dir = tempfile::tempdir().unwrap();
    let (desk, outbox) = desk(dir.path());

    let answer = desk.call(call(), false).await;

    assert_eq!(
        answer,
        Answer::Refused {
            errors: vec!["J-1/a1 is not an attempt running on this host".into()]
        }
    );
    assert_eq!(outbox.spool().after(&|_| 0).len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runtime_calls_brief_update_and_gets_the_cores_verdict() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let log = host.dir.path().join("mcp.log");
    let set = |value: &str| {
        json!({"mcp_call": {"tool": "brief_update", "log": log,
            "arguments": {"ops": [{"op": "set", "field": "next_step", "value": value}]}}})
    };

    let script = json!({"steps": [
        init("sess-1"),
        set("refused by the core"),
        set("accepted by the core"),
        result(&json!({"outcome": "finish"})),
    ]});
    link.send(1, host.assign("J-1", "T-1", &script)).await;
    let is_update = |b: &Body| matches!(b, Body::BriefUpdate(_));
    let mut verdicts = vec![
        (false, vec!["next_step: the core says no".to_owned()]),
        (true, vec![]),
    ]
    .into_iter();
    let mut updates = Vec::new();
    for _ in 0..2 {
        let msgs = link.until(is_update).await;
        let Some(Body::BriefUpdate(update)) = msgs.last().and_then(|m| m.body.clone()) else {
            panic!("{:?}", shapes(&msgs))
        };
        let (ok, errors) = verdicts.next().unwrap();
        link.send(
            0,
            core_msg::Body::BriefReply(BriefUpdateReply {
                request_id: update.request_id.clone(),
                ok,
                errors,
                directives: vec![],
            }),
        )
        .await;
        updates.push(update);
    }
    link.until(is_terminal).await;

    let values: Vec<(String, String)> = updates
        .iter()
        .map(|u| (u.ops[0].field.clone(), u.ops[0].value_json.clone()))
        .collect();
    assert_eq!(
        values,
        [
            ("next_step".into(), r#""refused by the core""#.into()),
            ("next_step".into(), r#""accepted by the core""#.into()),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "refused: next_step: the core says no\naccepted\n"
    );
}
