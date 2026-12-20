//! The usage probe against a scripted stand-in for interactive `claude` in
//! the daemon's own tmux server (flow 5 §1.6, J97), with a 2 s interval.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

use common::*;
use fc_daemon::probe::{Reading, parse_status, refreshed};
use fc_daemon::stream::epoch_ts;
use fc_proto::hostlink::v1::{
    RegisterReply, UsageProbe, UsageSample, daemon_msg::Body, usage_probe::State,
    usage_sample::Source,
};

/// Each prompt line (not `/clear`) feeds the status-line script one JSON
/// with a new API duration. The script fixes what each session does, so the
/// test never has to act between two of the probe's timers: the first
/// session ends after its second answer, and the second one answers only
/// its first prompt.
const FAKE_CLAUDE: &str = r#"#!/bin/bash
dir=$(dirname "$2"); n=0
session=$(( $(cat "$dir/sessions" 2>/dev/null || echo 0) + 1 ))
echo "$session" > "$dir/sessions"
echo "fake claude ready"
while IFS= read -r line; do
  case "$line" in
    /clear) ;;
    *) n=$((n+1))
       [ "$session" = 2 ] && [ "$n" -gt 1 ] && continue
       printf '{"cost":{"total_api_duration_ms":%d},"rate_limits":{"five_hour":{"used_percentage":%d,"resets_at":1797790800},"seven_day":{"used_percentage":60,"resets_at":1797955200}}}' $((n*100)) $((10+n)) | "$dir/statusline.sh" >/dev/null
       [ "$session" = 1 ] && [ "$n" = 2 ] && exit ;;
  esac
done
"#;

#[test]
fn the_status_line_json_becomes_a_probe_sample() {
    let written = UNIX_EPOCH + Duration::from_mins(29_963_000);
    let v: serde_json::Value = serde_json::json!({
        "cost": {"total_api_duration_ms": 443},
        "rate_limits": {"five_hour": {"used_percentage": 2, "resets_at": 1_797_790_800u64},
                        "seven_day": {"used_percentage": 59, "resets_at": 1_797_955_200u64}}});
    assert_eq!(
        parse_status(&v, written),
        Reading {
            written,
            api_ms: 443,
            sample: Some(UsageSample {
                five_h_pct: 2.0,
                seven_d_pct: 59.0,
                five_h_resets_at: Some(epoch_ts(1_797_790_800)),
                seven_d_resets_at: Some(epoch_ts(1_797_955_200)),
                sampled_at: Some(written.into()),
                source: Source::Probe as i32,
                ..UsageSample::default()
            }),
        }
    );
}

#[test]
fn only_a_rewrite_after_the_prompt_with_a_new_api_call_is_a_refresh() {
    let t = |s| UNIX_EPOCH + Duration::from_secs(s);
    let r = |written, api_ms| Reading {
        written,
        api_ms,
        sample: None,
    };
    let before = r(t(100), 400);
    assert!(refreshed(Some(&before), &r(t(201), 900), t(200)));
    // A timer rerun after the prompt but before its response.
    assert!(!refreshed(Some(&before), &r(t(201), 400), t(200)));
    // Written before the prompt.
    assert!(!refreshed(Some(&before), &r(t(199), 900), t(200)));
}

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn probe_msg(b: &Body) -> Option<String> {
    match b {
        Body::UsageSample(UsageSample {
            pool,
            five_h_pct,
            source,
            ..
        }) => Some(format!(
            "sample {pool} {five_h_pct} {:?}",
            Source::try_from(*source).unwrap()
        )),
        Body::UsageProbe(UsageProbe { pool, state, .. }) => Some(format!(
            "probe {pool} {:?}",
            State::try_from(*state).unwrap()
        )),
        Body::Accept(_)
        | Body::Reject(_)
        | Body::Started(_)
        | Body::RuntimeEvent(_)
        | Body::ResourceSample(_)
        | Body::BriefUpdate(_)
        | Body::Result(_)
        | Body::Death(_)
        | Body::Heartbeat(_)
        | Body::TokenRequest(_)
        | Body::Attachment(_)
        | Body::CleanupDone(_)
        | Body::CmdAck(_) => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_probe_samples_restarts_a_dead_session_and_reports_no_refresh() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = scripts.path().join("fake-claude");
    std::fs::write(&fake, FAKE_CLAUDE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 2\nrestart_unit_s = 1\nrestart_max_s = 2\ntmux_session = \"probe\"\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let reply = RegisterReply {
        session_epoch: 1,
        heartbeat_s: 3600,
        usage_probe_pool: "subscription:t".into(),
        ..RegisterReply::default()
    };
    let mut link = core.reply(reply).await;

    let mut seen = Vec::new();
    for _ in 0..9 {
        let m = link.until(|b| probe_msg(b).is_some()).await;
        seen.push(probe_msg(m.last().unwrap().body.as_ref().unwrap()).unwrap());
    }
    assert_eq!(
        seen,
        [
            "sample subscription:t 11 Probe",
            "sample subscription:t 12 Probe",
            // The first session is gone.
            "probe subscription:t Down",
            "probe subscription:t Restarted",
            // A new session starts its count again.
            "sample subscription:t 11 Probe",
            "probe subscription:t NoRefresh",
            "probe subscription:t NoRefresh",
            "probe subscription:t Down",
            "probe subscription:t Restarted",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs the real interactive claude and spends one cheap prompt"]
async fn the_real_probe_ships_a_sample() {
    let mut core = Core::start().await;
    let host = Host::with_config(
        &core,
        "[probe]\ninterval_s = 20\ntmux_session = \"real-probe\"\n",
    );
    let _tmux = host.probe_tmux();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let reply = RegisterReply {
        session_epoch: 1,
        heartbeat_s: 3600,
        usage_probe_pool: "subscription:real".into(),
        ..RegisterReply::default()
    };
    let mut link = core.reply(reply).await;
    let m = link.until(|b| probe_msg(b).is_some()).await;
    let body = m.last().unwrap().body.clone().unwrap();
    eprintln!("{body:?}");
    assert!(
        matches!(body, Body::UsageSample(s) if s.source == Source::Probe as i32 && s.pool == "subscription:real")
    );
}
