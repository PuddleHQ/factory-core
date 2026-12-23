//! The usage probe when `claude` asks to trust more than the probe's own
//! folder (J97).

mod common;

use std::os::unix::fs::PermissionsExt;

use common::*;
use fc_proto::hostlink::v1::{RegisterReply, UsageProbe, daemon_msg::Body, usage_probe::State};

/// Paints what `claude` 2.1.353 shows when its directory is inside a git
/// repository, and ends on the first key, as the selected "No, exit" does.
const FAKE_CLAUDE: &str = r#"#!/bin/bash
dir=$(dirname "$2")
printf ' Trust this repository?\n\n /srv/some-repo\n\n Files here can run code without asking. Learn more\n\n > No, exit\n   Yes, I trust this repository\n'
IFS= read -r line
touch "$dir/answered"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_probe_answers_no_trust_dialog_but_its_own_folders() {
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

    // The probe asks again after its backoff, and claude asks again.
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let m = link.until(|b| matches!(b, Body::UsageProbe(_))).await;
        if let Some(Body::UsageProbe(p)) = m.last().unwrap().body.clone() {
            seen.push(p);
        }
    }
    let refused = UsageProbe {
        pool: "subscription:t".into(),
        state: State::Down as i32,
        detail: "claude asks \"Trust this repository? /srv/some-repo\" and the probe trusts \
                 only its own folder: put state_dir outside a git repository"
            .into(),
    };
    assert_eq!(seen, [refused.clone(), refused]);
    assert!(
        !host.dir.path().join("state/probe/answered").exists(),
        "no key reached the dialog"
    );
}

/// Paints nothing for a second, then the dialog `claude` shows for a new
/// folder. It misses the first arrow key, as a `claude` can that has painted
/// and does not read its keys yet. It records each key, ends on an Enter at
/// "No, exit", and answers prompts after one at "Yes" like the status-line
/// stand-in of `probe.rs`.
const FOLDER_CLAUDE: &str = r#"#!/bin/bash
[ "$1" = --version ] && { echo "2.1.353 (Claude Code)"; exit; }
dir=$(dirname "$2"); n=0; arrows=0; no='>'; yes=' '
paint() {
  printf '\033[H\033[2J Trust this folder?\n\n %s\n\n %s No, exit\n %s Yes, I trust this folder\n' "$dir" "$no" "$yes"
}
sleep 1
stty -echo
paint
while IFS= read -rsn1 key; do
  if [ -z "$key" ]; then
    echo "enter at $yes" >> "$dir/keys"
    [ "$yes" = '>' ] && break
    exit
  fi
  read -rsn2 rest
  echo "arrow $rest" >> "$dir/keys"
  arrows=$((arrows+1))
  [ "$arrows" = 1 ] && continue
  no=' '; yes='>'
  paint
done
printf '\033[H\033[2Jready\n'
while IFS= read -r line; do
  case "$line" in
    /clear) ;;
    *) n=$((n+1))
       printf '{"cost":{"total_api_duration_ms":%d},"rate_limits":{"five_hour":{"used_percentage":33,"resets_at":1797790800},"seven_day":{"used_percentage":60,"resets_at":1797955200}}}' $((n*100)) | "$dir/statusline.sh" >/dev/null ;;
  esac
done
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_probe_trusts_its_own_folder_and_then_samples() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = scripts.path().join("claude");
    std::fs::write(&fake, FOLDER_CLAUDE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // No probe command: the probe runs the claude-cli runtime's binary.
    let host = Host::with_config(
        &core,
        &format!(
            "[runtimes.claude-cli]\nbin = \"{}\"\n[probe]\ninterval_s = 2\ntmux_session = \"probe\"\n",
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

    let seen = link
        .until(|b| matches!(b, Body::UsageProbe(_) | Body::UsageSample(_)))
        .await;
    let Some(Body::UsageSample(sample)) = seen.last().unwrap().body.clone() else {
        panic!("not a sample: {:?}", seen.last());
    };
    assert_eq!(
        (sample.pool.as_str(), sample.five_h_pct),
        ("subscription:t", 33.0)
    );
    // The arrow that was missed is sent again, and Enter only once "Yes" is
    // selected.
    assert_eq!(
        std::fs::read_to_string(host.dir.path().join("state/probe/keys")).unwrap(),
        "arrow [B\narrow [B\nenter at >\n"
    );
}

/// Shows the dialog and records the keys, and none has an effect.
const DEAF_CLAUDE: &str = "#!/bin/bash\n\
    stty -echo -icanon\n\
    printf ' Trust this folder?\\n\\n /srv/x\\n\\n > No, exit\\n   Yes, I trust this folder\\n'\n\
    exec cat > \"$(dirname \"$2\")/keys\"\n";

/// A prompt that is typed at the dialog would answer it with "No, exit".
#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_that_takes_no_key_is_a_failed_start() {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let fake = scripts.path().join("fake-claude");
    std::fs::write(&fake, DEAF_CLAUDE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\ninterval_s = 1\ncommand = \"{}\"\n",
            fake.display()
        ),
    );
    let _tmux = host.probe_tmux();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let reply = RegisterReply {
        usage_probe_pool: "subscription:t".into(),
        ..register_reply(1)
    };
    let mut link = core.reply(reply).await;

    // The harness waits 30 s for one message, which is as long as the start.
    let started = std::time::Instant::now();
    let report = loop {
        if let Some(m) = link.next().await {
            break m;
        }
        assert!(started.elapsed() < 3 * WAIT, "no report came");
    };

    let Some(Body::UsageProbe(p)) = report.body else {
        panic!("not a report: {report:?}")
    };
    assert_eq!(
        (p.state(), p.detail.as_str()),
        (
            State::Down,
            "claude did not get past its first screen in 30s"
        )
    );
    let keys = std::fs::read_to_string(host.dir.path().join("state/probe/keys")).unwrap();
    let arrows = keys.matches("\u{1b}[B").count();
    assert_eq!(keys, "\u{1b}[B".repeat(arrows), "no Enter at \"No, exit\"");
    // One at the start, and one more after each 3 s at the earliest.
    assert!((1..=10).contains(&arrows), "{arrows} arrows");
}
