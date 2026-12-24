//! The usage probe before `claude` shows its prompt: the trust dialog, and a
//! screen that the probe does not know (flow 5 §1.6, F5-J78 and F5-J79).
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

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
/// and does not read its keys yet. It records each key and ends on an Enter at
/// "No, exit". After one at "Yes" it paints what `claude` 2.1.355 did
/// (recorded, 2026-12-24): the header and a notice, then the prompt, and the
/// status line last. It records what is typed before that, and answers
/// prompts like the status-line stand-in of `probe.rs`.
const FOLDER_CLAUDE: &str = r#"#!/bin/bash
[ "$1" = --version ] && { echo "2.1.355 (Claude Code)"; exit; }
dir=$(dirname "$2"); n=0; arrows=0; no='❯'; yes=' '
paint() {
  printf '\033[H\033[2J Trust this folder?\n\n %s\n\n Files here can run code without asking. Learn more\n\n %s No, exit\n %s Yes, I trust this folder\n\n enter to confirm · esc to cancel\n' "$dir" "$no" "$yes"
}
sleep 1
stty -echo
paint
while IFS= read -rsn1 key; do
  if [ -z "$key" ]; then
    echo "enter at $yes" >> "$dir/keys"
    [ "$yes" = '❯' ] && break
    exit
  fi
  read -rsn2 rest
  echo "arrow $rest" >> "$dir/keys"
  arrows=$((arrows+1))
  [ "$arrows" = 1 ] && continue
  no=' '; yes='❯'
  paint
done
rule=$(printf '─%.0s' {1..160})
printf '\033[H\033[2J ▐▛███▛█   Claude Code v2.1.355\n▝▜██████▀  Haiku 5.5\n ▝▝   ▝▝   %s\n\n%100s used 81%% of your weekly limit · Update available\n%s\n' "$dir" "You've" "$rule"
IFS= read -rt 3 early && echo "typed $early" >> "$dir/keys"
printf '❯ Try "write a test for <filepath>"\n%s\n  %s\n  ⏵⏵ auto mode on (shift+tab to cycle)\n' "$rule" "$(echo '{}' | "$dir/statusline.sh")"
while IFS= read -r line; do
  case "$line" in
    /clear) ;;
    *) n=$((n+1))
       printf '{"cost":{"total_api_duration_ms":%d},"rate_limits":{"five_hour":{"used_percentage":33,"resets_at":1797790800},"seven_day":{"used_percentage":60,"resets_at":1797955200}}}' $((n*100)) | "$dir/statusline.sh" >/dev/null ;;
  esac
done
"#;

fn fake_claude(dir: &tempfile::TempDir, script: &str) -> PathBuf {
    let fake = dir.path().join("claude");
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

/// A probe of `script` gets past the first screen and samples, and no key
/// but the two arrows and the Enter at "Yes" came before the prompt.
/// The start takes 8 s, and the probe waits 20: a dialog that it does not
/// pass fails the test before 30 s, which is no time limit of the tests.
async fn trusts_and_samples(script: &str) {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    // No probe command: the probe runs the claude-cli runtime's binary.
    let host = Host::with_config(
        &core,
        &format!(
            "[runtimes.claude-cli]\nbin = \"{}\"\n[probe]\ninterval_s = 1\nstart_wait_s = 20\nrefresh_wait_s = 30\ntmux_session = \"probe\"\n",
            fake_claude(&scripts, script).display()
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
        "arrow [B\narrow [B\nenter at ❯\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_probe_trusts_its_own_folder_and_waits_for_the_prompt() {
    trusts_and_samples(FOLDER_CLAUDE).await;
}

/// The number before "Yes" is no mark of the selection (issue 104).
#[tokio::test(flavor = "multi_thread")]
async fn a_numbered_trust_dialog_gets_enter_only_at_yes() {
    let numbered = FOLDER_CLAUDE
        .replace("%s No, exit", "%s 1. No, exit")
        .replace("%s Yes, I trust", "%s 2. Yes, I trust");
    trusts_and_samples(&numbered).await;
}

/// The report of a failed start of a `claude` that shows `pane` and takes no
/// key, and the keys that reached it. The probe waits 5 s here, not 30: a
/// test this short proves a caught mutant at once (docs/08-quality-gates.md).
/// A stand-in that a busy machine did not start in that time has no `keys`
/// yet, and the probe's next start counts.
async fn failed_start(pane: &str) -> (String, String) {
    let mut core = Core::start().await;
    let scripts = tempfile::tempdir().unwrap();
    let script = format!(
        "#!/bin/bash\nstty -echo -icanon\ncat <<'PANE'\n{pane}\nPANE\n\
         exec cat > \"$(dirname \"$2\")/keys\"\n"
    );
    let host = Host::with_config(
        &core,
        &format!(
            "[probe]\nstart_wait_s = 5\nrestart_unit_s = 2\nrestart_max_s = 2\ncommand = \"{}\"\n",
            fake_claude(&scripts, &script).display()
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

    for _ in 0..3 {
        let report = link.next().await.unwrap();
        let Some(Body::UsageProbe(p)) = report.body else {
            panic!("not a report: {report:?}")
        };
        assert_eq!(p.state(), State::Down);
        if let Ok(keys) = std::fs::read_to_string(host.dir.path().join("state/probe/keys")) {
            return (p.detail, keys);
        }
    }
    panic!("the stand-in for claude never started in time");
}

/// A prompt that is typed at the dialog would answer it with "No, exit".
#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_that_takes_no_key_is_a_failed_start() {
    let (detail, keys) =
        failed_start(" Trust this folder?\n\n /srv/x\n\n > No, exit\n   Yes, I trust this folder")
            .await;
    assert_eq!(detail, "claude did not get past its first screen in 5s");
    let arrows = keys.matches("\u{1b}[B").count();
    assert_eq!(keys, "\u{1b}[B".repeat(arrows), "no Enter at \"No, exit\"");
    // One at the start, and one more after each 3 s at the earliest.
    assert!((1..=2).contains(&arrows), "{arrows} arrows");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_that_does_not_say_which_answer_is_selected_gets_no_key() {
    let both = failed_start(
        " Trust this folder?\n\n /srv/x\n\n > 1. No, exit\n > 2. Yes, I trust this folder",
    );
    let neither = failed_start(
        " Trust this folder?\n\n /srv/x\n\n * 1. No, exit\n   2. Yes, I trust this folder",
    );
    let failed = (
        "claude did not get past its first screen in 5s".to_owned(),
        String::new(),
    );
    assert_eq!(tokio::join!(both, neither), (failed.clone(), failed));
}

/// Enter would accept what this one asks (issue 104).
#[tokio::test(flavor = "multi_thread")]
async fn a_screen_the_probe_does_not_know_is_down_and_gets_no_key() {
    let (detail, keys) = failed_start(
        " Do you want to work in this folder?\n\n /srv/x\n\n > 1. Yes, I trust this folder\n   2. No, exit",
    )
    .await;
    assert_eq!(
        (detail.as_str(), keys.as_str()),
        (
            "claude shows a screen the probe does not know, without the probe's status line \
             after 5s: `tmux -S tmux.sock attach` in state_dir shows it",
            ""
        )
    );
}
