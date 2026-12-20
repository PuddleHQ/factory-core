//! One real `claude -p` run through the daemon (cheap: haiku, no tools).
//! Spends subscription usage, so it is ignored by default:
//! `cargo test -p fc-daemon --test claude_smoke -- --ignored --nocapture`.

mod common;

use common::*;
use fc_proto::hostlink::v1::{Limits, RegisterReply, ToolProfile, core_msg, daemon_msg::Body};
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real claude CLI and spends usage"]
async fn a_real_claude_run_returns_structured_output() {
    let mut core = Core::start().await;
    let host = Host::with_config(&core, "[runtimes.claude-cli]\nslots = 1\n");
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    let rt = &reg.runtimes[0];
    eprintln!(
        "runtime: {} {} available={} {}",
        rt.runtime, rt.version, rt.available, rt.probe_detail
    );
    assert!(rt.available, "claude-cli unavailable: {}", rt.probe_detail);
    let mut link = core
        .reply(RegisterReply {
            session_epoch: 1,
            heartbeat_s: 3600,
            ..RegisterReply::default()
        })
        .await;

    let core_msg::Body::Assign(mut assign) = host.assign("J-smoke", "T-smoke", &Value::Null) else {
        unreachable!()
    };
    assign.runtime = "claude-cli".into();
    assign.model = "haiku".into();
    assign.rendered_prompt = "Return the structured result with outcome set to finish and note set to hello. Do nothing else.".into();
    assign.result_schema_json = json!({"type": "object", "properties": {"outcome": {"type": "string", "enum": ["finish"]},
        "note": {"type": "string"}}, "required": ["outcome", "note"], "additionalProperties": false}).to_string();
    assign.limits = Some(Limits {
        turn_ceiling: 5,
        ..Limits::default()
    });
    assign.tools = Some(ToolProfile::default());
    link.send(1, core_msg::Body::Assign(assign)).await;
    let msgs = link
        .until(|b| matches!(b, Body::Result(_) | Body::Death(_)))
        .await;
    for m in &msgs {
        eprintln!("{} {:?}", m.seq, m.body.as_ref().unwrap());
    }
    let Some(Body::Result(r)) = &msgs.last().unwrap().body else {
        panic!("no Result")
    };
    assert_eq!(
        serde_json::from_slice::<Value>(&r.payload_json).unwrap(),
        json!({"outcome": "finish", "note": "hello"})
    );
    assert_eq!(r.exit.clone().unwrap().code, Some(0));
    assert_eq!(
        r.branch.clone().unwrap().remote_head_sha,
        "",
        "nothing was pushed"
    );
}
