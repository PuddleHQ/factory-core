//! The usage probe against a scripted stand-in for interactive `claude` in
//! the daemon's own tmux server (flow 5 §1.6, J97), with an interval of 1 s
//! or 2 s. Each test takes less than 15 s, so that the mutants gate can tell
//! a caught mutant from a time limit (docs/08-quality-gates.md).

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

/// Like every stand-in here it shows the probe's status line, which `claude`
/// has below its prompt, and never the trust dialog, as in a folder that is
/// trusted. Each prompt line (not `/clear`) feeds the status-line script one JSON
/// with an API duration that no answer before it had. The script fixes what each session does, so the
/// test never has to act between two of the probe's timers: the first
/// session ends after its first answer, and the second one answers 1.5 s
/// late, which is later than half the interval.
const FAKE_CLAUDE: &str = r#"#!/bin/bash
dir=$(dirname "$2"); n=0
session=$(( $(cat "$dir/sessions" 2>/dev/null || echo 0) + 1 ))
echo "$session" > "$dir/sessions"
echo usage-probe
while IFS= read -r line; do
  case "$line" in
    /clear) ;;
    *) n=$((n+1))
       [ "$session" = 2 ] && sleep 1.5
       printf '{"cost":{"total_api_duration_ms":%d},"rate_limits":{"five_hour":{"used_percentage":%d,"resets_at":1797790800},"seven_day":{"used_percentage":60,"resets_at":1797955200}}}' $((session*1000+n)) $((10+n)) | "$dir/statusline.sh" >/dev/null
       [ "$session" = 1 ] && exit ;;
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
    // Written before the prompt, or at its very moment.
    assert!(!refreshed(Some(&before), &r(t(199), 900), t(200)));
    assert!(!refreshed(Some(&before), &r(t(200), 900), t(200)));
    // No file before the prompt: any rewrite after it counts.
    assert!(refreshed(None, &r(t(201), 400), t(200)));
}

#[test]
fn a_status_line_without_both_windows_is_no_sample() {
    let written = UNIX_EPOCH + Duration::from_mins(29_950_000);
    let v = serde_json::json!({"rate_limits": {"five_hour": {"used_percentage": 2}}});
    assert_eq!(
        parse_status(&v, written),
        Reading {
            written,
            api_ms: 0,
            sample: None,
        }
    );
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

/// The first `n` messages of the probe of a `claude` that is `script`.
///
/// An answer is five processes after the prompt: 5 ms on an idle machine and
/// 20 ms beside 64 busy loops (measured, 2026-12-23). With the wait of half
/// the interval, an answer that load held up was no refresh, as the late
/// answer of the second session would be. So the probe waits 30 s here. It
/// samples as soon as an answer is there, and every prompt of these tests is
/// answered: the wait is a limit that no run sits out.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
async fn messages(script: &str, n: usize) -> Vec<String> {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = fake_claude(scripts.path(), script);
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 1\nrefresh_wait_s = 30\nrestart_unit_s = 1\nrestart_max_s = 2\ntmux_session = \"probe\"\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let (_daemon, mut link) = probing(&mut core, &host).await;
    let mut seen = Vec::new();
    while seen.len() < n {
        let m = link.until(|b| probe_msg(b).is_some()).await;
        seen.push(probe_msg(m.last().unwrap().body.as_ref().unwrap()).unwrap());
    }
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn the_probe_samples_and_restarts_a_dead_session() {
    assert_eq!(
        messages(FAKE_CLAUDE, 4).await,
        [
            "sample subscription:t 11 Probe",
            // The first session is gone.
            "probe subscription:t Down",
            "probe subscription:t Restarted",
            // A new session starts its count again, and its late answer
            // is in time.
            "sample subscription:t 11 Probe",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_prompt_of_a_session_brings_a_sample() {
    let stays = FAKE_CLAUDE.replace("&& exit", "&& continue");
    assert_eq!(
        messages(&stays, 2).await,
        [
            "sample subscription:t 11 Probe",
            "sample subscription:t 12 Probe",
        ]
    );
}

/// A daemon of `host`, linked with probe pool `subscription:t`.
async fn probing(core: &mut Core, host: &Host) -> (Daemon, Link) {
    probing_in(core, host, &[]).await
}

async fn probing_in(
    core: &mut Core,
    host: &Host,
    env: &[(&str, &std::path::Path)],
) -> (Daemon, Link) {
    let daemon = Daemon(host.spawn_daemon_in(1, env));
    core.register().await;
    let reply = RegisterReply {
        session_epoch: 1,
        heartbeat_s: 3600,
        usage_probe_pool: "subscription:t".into(),
        ..RegisterReply::default()
    };
    (daemon, core.reply(reply).await)
}

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn fake_claude(dir: &std::path::Path, script: &str) -> std::path::PathBuf {
    let fake = dir.join("fake-claude");
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

/// The next `n` messages of the probe as (state, detail). All of them are
/// reports: a sample among them fails the test, and does not keep it waiting.
async fn reports(link: &mut Link, n: usize) -> Vec<(State, String)> {
    let mut got = Vec::new();
    while got.len() < n {
        let m = link.until(|b| probe_msg(b).is_some()).await;
        let body = m.last().and_then(|m| m.body.clone());
        assert!(
            matches!(body, Some(Body::UsageProbe(_))),
            "a report was due after {got:?}, and this came: {body:?}"
        );
        if let Some(Body::UsageProbe(p)) = body {
            assert_eq!(p.pool, "subscription:t");
            got.push((p.state(), p.detail));
        }
    }
    got
}

/// Starts, paints, and ends before the probe looks at its pane, every time.
const SHORT_LIVED: &str = "#!/bin/bash\necho ready\n";

/// A probe with the backoff cap `cap_s` whose `claude` dies after each start
/// waits `waits` before its restarts.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
async fn restarts_after(cap_s: u64, waits: &[u64]) {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = fake_claude(scripts.path(), SHORT_LIVED);
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 1\nrestart_unit_s = 1\nrestart_max_s = {cap_s}\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let (_daemon, mut link) = probing(&mut core, &host).await;
    // Pair by pair, so that a wrong wait fails the test as soon as it shows.
    for wait in waits {
        assert_eq!(
            reports(&mut link, 2).await,
            [
                (State::Down, "the tmux session or claude is gone".to_owned()),
                (State::Restarted, format!("after {wait} s")),
            ]
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_keeps_dying_is_restarted_with_a_doubling_capped_backoff() {
    tokio::join!(
        restarts_after(600, &[1, 2, 4]),
        restarts_after(2, &[1, 2, 2])
    );
}

/// Answers each prompt line 2.5 s late, after the 1 s (half the 2 s
/// interval) the probe waits for a refresh.
const SLOW: &str = r#"#!/bin/bash
dir=$(dirname "$2"); n=0
echo usage-probe
while IFS= read -r line; do
  case "$line" in
    /clear) ;;
    *) n=$((n+1)); sleep 2.5
       printf '{"cost":{"total_api_duration_ms":%d},"rate_limits":{"five_hour":{"used_percentage":5,"resets_at":1797790800},"seven_day":{"used_percentage":6,"resets_at":1797955200}}}' $((n*100)) | "$dir/statusline.sh" >/dev/null ;;
  esac
done
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_later_than_half_the_interval_is_no_refresh() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = fake_claude(scripts.path(), SLOW);
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 2\nrestart_unit_s = 1\nrestart_max_s = 1\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let (_daemon, mut link) = probing(&mut core, &host).await;
    let late = (
        State::NoRefresh,
        "usage.json was not rewritten after the prompt".to_owned(),
    );
    assert_eq!(
        reports(&mut link, 3).await,
        [
            late.clone(),
            late,
            (
                State::Down,
                "two prompts in a row brought no refresh".to_owned()
            ),
        ]
    );
}

/// Reads every line and answers none.
const SILENT: &str = "#!/bin/bash\necho usage-probe\nwhile IFS= read -r line; do :; done\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_answers_no_prompt_is_reported_twice_and_restarted() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = fake_claude(scripts.path(), SILENT);
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 1\nrestart_unit_s = 1\nrestart_max_s = 1\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let (_daemon, mut link) = probing(&mut core, &host).await;
    let silent = (
        State::NoRefresh,
        "usage.json was not rewritten after the prompt".to_owned(),
    );
    assert_eq!(
        reports(&mut link, 4).await,
        [
            silent.clone(),
            silent,
            (
                State::Down,
                "two prompts in a row brought no refresh".to_owned()
            ),
            (State::Restarted, "after 1 s".to_owned()),
        ]
    );
}

/// A call of tmux has 10 s. The first one, which ends an old session, has no answer
/// either and is not reported.
#[tokio::test(flavor = "multi_thread")]
async fn a_tmux_that_does_not_answer_is_reported() {
    let mut core = Core::start().await;
    let bin = tempfile::tempdir().unwrap();
    let tmux = fake_claude(bin.path(), "#!/bin/sh\nexec sleep 1000\n");
    std::fs::rename(tmux, bin.path().join("tmux")).unwrap();
    let host = Host::new(&core);
    let path = std::env::var("PATH").unwrap();
    let path = format!("{}:{path}", bin.path().display());

    let env = [("PATH", std::path::Path::new(&path))];
    let (_daemon, mut link) = probing_in(&mut core, &host, &env).await;

    let why = "tmux starts no session: no answer in 10s".to_owned();
    assert_eq!(reports(&mut link, 1).await, [(State::Down, why)]);
}

/// Records how it was started, and takes no prompt.
const RECORDER: &str = "#!/bin/bash\n\
    printf '%s\\n' \"$@\" > \"$0.args.tmp\"\n\
    mv \"$0.args.tmp\" \"$0.args\"\n\
    echo usage-probe\n\
    while IFS= read -r line; do :; done\n";

/// The probe has no tools and nothing of the user (flow 5 §1.6, F5-J75).
#[tokio::test(flavor = "multi_thread")]
async fn the_probe_starts_claude_without_auto_memory_and_the_accounts_mcp_servers() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = fake_claude(scripts.path(), RECORDER);
    let host = Host::with_config(
        &core,
        &format!("[probe]\ncommand = \"{}\"\n", fake.display()),
    );
    let _tmux = host.probe_tmux();
    let _probing = probing(&mut core, &host).await;

    let args = scripts.path().join("fake-claude.args");
    assert!(
        eventually(|| args.exists()).await,
        "the probe starts claude"
    );
    let settings = host.dir.path().join("state/probe/settings.json");
    assert_eq!(
        std::fs::read_to_string(&args).unwrap(),
        format!(
            "--settings\n{}\n--setting-sources\nproject,local\n--strict-mcp-config\n\
             --model\nhaiku\n--tools\n\n",
            settings.display()
        )
    );
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(settings).unwrap()).unwrap();
    assert_eq!(
        settings["env"],
        serde_json::json!({"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"})
    );
}

/// The first report or sample of a probe whose tmux fails its first
/// `failures` calls of `new-session`, as it does when the call reaches a
/// server that is about to exit. With it, how many calls there were until then.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
async fn first_message_after(failures: u32) -> (Option<Body>, usize) {
    let mut core = Core::start().await;
    let bin = tempfile::tempdir().unwrap();
    let tmux = bin.path().join("tmux");
    let script = format!(
        r#"#!/bin/bash
PATH=${{PATH#*:}}
for arg; do
  if [ "$arg" = new-session ]; then
    echo >> "$0.calls"
    if [ "$(wc -l < "$0.calls")" -le {failures} ]; then
      echo "server exited unexpectedly" >&2
      exit 1
    fi
  fi
done
exec tmux "$@"
"#
    );
    std::fs::write(&tmux, script).unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.path().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let fake = fake_claude(bin.path(), FAKE_CLAUDE);
    let config = format!(
        "[probe]\ninterval_s = 1\nrefresh_wait_s = 30\ncommand = \"{}\"\n",
        fake.display()
    );
    let host = Host::with_config(&core, &config);
    let _tmux = host.probe_tmux();
    let env = [("PATH", std::path::Path::new(&path))];
    let (_daemon, mut link) = probing_in(&mut core, &host, &env).await;
    let messages = link.until(|b| probe_msg(b).is_some()).await;
    let calls = std::fs::read(bin.path().join("tmux.calls")).unwrap();
    (messages.last().and_then(|m| m.body.clone()), calls.len())
}

/// F5-J106: the session before it was the last one of its server, which can
/// still be there when the new one starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_probe_starts_although_the_server_of_the_session_before_it_is_exiting() {
    let (first, calls) = first_message_after(1).await;
    assert_eq!(
        (first.as_ref().and_then(probe_msg).as_deref(), calls),
        (Some("sample subscription:t 11 Probe"), 2)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_probe_that_tmux_starts_no_session_for_is_down_at_once_with_the_reason() {
    let (first, calls) = first_message_after(1000).await;
    let Some(Body::UsageProbe(report)) = first else {
        panic!("no report: {first:?}")
    };
    assert_eq!(
        (report.state(), report.detail.as_str(), calls),
        (
            State::Down,
            "tmux starts no session: server exited unexpectedly",
            5
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_probe_without_claude_or_its_files_is_down() {
    let mut core = Core::start().await;
    let bin = tempfile::tempdir().unwrap();
    let at = |name: &str| bin.path().join(name);
    // The `claude` on the PATH is a shim, and mise knows of none behind it yet.
    std::fs::create_dir(at("shims")).unwrap();
    std::fs::write(at("shims/claude"), "").unwrap();
    let script = "#!/bin/sh\ncat \"$0.knows\"\necho >> \"$0.calls\"\n";
    std::fs::rename(fake_claude(bin.path(), script), at("mise")).unwrap();
    let asked = || std::fs::read(at("mise.calls")).map_or(0, |calls| calls.len());
    let dirs = [at("shims"), bin.path().to_owned()].into_iter();
    let path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(dirs.chain(std::env::split_paths(&path))).unwrap();
    let host = Host::with_config(&core, "[probe]\ninterval_s = 1\n");
    let _tmux = host.probe_tmux();
    let env = [("PATH", std::path::Path::new(&path))];
    let (_daemon, mut link) = probing_in(&mut core, &host, &env).await;
    let told = "no claude binary for the probe: claude not found".to_owned();
    assert_eq!(reports(&mut link, 1).await, [(State::Down, told.clone())]);

    // It is looked for at the next session, and the same reason is told once.
    drop(link);
    core.register().await;
    let link = core.reply(register_reply(2)).await;
    while asked() < 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // At the one after that it is there.
    let claude = fake_claude(bin.path(), SHORT_LIVED);
    std::fs::write(at("mise.knows"), claude.display().to_string()).unwrap();
    drop(link);
    core.register().await;
    let mut link = core.reply(register_reply(3)).await;
    let gone = "the tmux session or claude is gone".to_owned();
    assert_eq!(
        reports(&mut link, 2).await,
        // Nobody acked the first one, so it comes again.
        [(State::Down, told), (State::Down, gone)]
    );

    let mut core = Core::start().await;
    let host = Host::with_config(&core, "[probe]\ncommand = \"/bin/true\"\n");
    std::fs::create_dir_all(host.dir.path().join("state/probe/statusline.sh")).unwrap();
    let (_daemon, mut link) = probing(&mut core, &host).await;
    assert_eq!(
        reports(&mut link, 1).await,
        [(
            State::Down,
            "probe files: Is a directory (os error 21)".to_owned()
        )]
    );
}

/// The probe reports at once here, as there is no `claude`. A probe that ran
/// before the core named a pool would report first, and without a pool.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_host_with_a_pool_runs_the_probe() {
    let mut core = Core::start().await;
    let host = Host::with_config(
        &core,
        "[runtimes.claude-cli]\nbin = \"/nonexistent/claude\"\n",
    );
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    drop(core.reply(register_reply(1)).await);
    core.register().await;
    let reply = RegisterReply {
        usage_probe_pool: "subscription:t".into(),
        ..register_reply(2)
    };
    let mut link = core.reply(reply).await;

    // `reports` fails on a report of another pool.
    assert_eq!(
        reports(&mut link, 1).await,
        [(
            State::Down,
            "no claude binary for the probe: claude not found".to_owned()
        )]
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
    let cwd = host.dir.path().join("state/probe");
    let _memory = plant_auto_memory(&cwd);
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
    assert_eq!(context_sources(&cwd), ["session userEmail"]);
}
