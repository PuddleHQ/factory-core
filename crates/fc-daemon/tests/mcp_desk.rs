//! The MCP server's edges: replies to what is not a `brief_update`, the
//! daemon's socket answering a call or a malformed line, and the stdio
//! process when the daemon is not there.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use fc_daemon::mcp::{Answer, Call, Desk, handle};
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{BriefUpdateReply, daemon_msg::Body};
use serde_json::{Value, json};

fn tool_call(name: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": name, "arguments": {"ops": []}}})
}

#[test]
fn directives_ride_on_an_accepted_call_and_unknown_tools_and_methods_are_errors() {
    let accepted = handle(&tool_call("brief_update"), |_| Answer::Accepted {
        directives: vec!["stop".into(), "commit".into()],
    });
    let never = |_: &Value| -> Answer { unreachable!("no brief_update") };
    let unknown_tool = handle(&tool_call("submit_result"), never);
    let unknown_method = handle(
        &json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}),
        never,
    );

    assert_eq!(
        accepted,
        Some(json!({"jsonrpc": "2.0", "id": 3, "result": {
            "content": [{"type": "text", "text": "accepted; directives: stop; commit"}],
            "isError": false}}))
    );
    assert_eq!(
        unknown_tool,
        Some(json!({"jsonrpc": "2.0", "id": 3, "error": {
            "code": -32602, "message": "unknown tool \"submit_result\""}}))
    );
    assert_eq!(
        unknown_method,
        Some(json!({"jsonrpc": "2.0", "id": 4, "error": {
            "code": -32601, "message": "method resources/list not found"}}))
    );
}

fn desk(dir: &Path) -> (Arc<Desk>, Outbox) {
    let outbox = Outbox::new(Spool::open(&dir.join("spool"), "boot-a").unwrap());
    (Arc::new(Desk::new(outbox.clone(), "boot-a")), outbox)
}

#[tokio::test]
async fn a_call_with_bad_ops_is_refused_without_spooling() {
    let dir = tempfile::tempdir().unwrap();
    let (desk, outbox) = desk(dir.path());

    let answer = desk
        .call(
            Call {
                job_id: "J-1".into(),
                attempt: 1,
                ops: json!({"op": "set"}),
            },
            true,
        )
        .await;

    assert_eq!(
        answer,
        Answer::Refused {
            errors: vec!["ops must be a non-empty array".into()]
        }
    );
    assert_eq!(outbox.spool().after(&|_| 0).len(), 0);
}

/// One line to the daemon's socket, and the line it answers.
fn ask(socket: &Path, line: &str) -> Value {
    let mut s = UnixStream::connect(socket).unwrap();
    s.write_all(line.as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut reply = String::new();
    s.read_to_string(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_socket_answers_a_call_with_the_cores_verdict_and_a_malformed_line_with_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let (desk, outbox) = desk(dir.path());
    let socket = dir.path().join("mcp.sock");
    let live = |key: &fc_daemon::ledger::AttemptKey| key.job_id == "J-1";
    let (serving, path) = (desk.clone(), socket.clone());
    tokio::spawn(async move { serving.serve(&path, live).await });
    let ready = socket.clone();
    for _ in 0..3_000 {
        if ready.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let malformed = tokio::task::spawn_blocking({
        let socket = socket.clone();
        move || ask(&socket, "{\"job_id\": 1}\n")
    });
    assert_eq!(
        malformed.await.unwrap(),
        json!({"status": "refused", "errors": [
            "malformed call: invalid type: integer `1`, expected a string at line 1 column 12"]})
    );

    let call = serde_json::to_string(&Call {
        job_id: "J-1".into(),
        attempt: 1,
        ops: json!([{"op": "set", "field": "next_step", "value": "ship"}]),
    })
    .unwrap();
    let asked = tokio::task::spawn_blocking({
        let socket = socket.clone();
        move || ask(&socket, &format!("{call}\n"))
    });
    // The core's verdict, once the update is in the spool.
    for _ in 0..3_000 {
        let spooled = outbox.spool().after(&|_| 0);
        if let Some(Body::BriefUpdate(u)) = spooled.first().and_then(|m| m.body.clone()) {
            desk.reply(BriefUpdateReply {
                request_id: u.request_id,
                ok: true,
                errors: vec![],
                directives: vec!["wrap up".into()],
            });
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        asked.await.unwrap(),
        json!({"status": "accepted", "directives": ["wrap up"]})
    );
}

#[test]
fn the_stdio_server_skips_lines_that_are_not_json_and_refuses_when_the_daemon_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
        .args(["mcp", "--socket"])
        .arg(dir.path().join("absent.sock"))
        .args(["--job", "J-1", "--attempt", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "not json").unwrap();
    writeln!(stdin, "{}", tool_call("brief_update")).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();

    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 3, "result": {"content": [{"type": "text",
                "text": "refused: the daemon is not reachable: No such file or directory (os error 2)"}],
                "isError": true}})
        )
    );
}
