//! The usage probe when `claude` asks to trust more than the probe's own
//! folder (J97). A file of its own: the probe tests share one tmux server
//! per host id, and test binaries run one after the other.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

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

struct Tmux(&'static str);

impl Drop for Tmux {
    fn drop(&mut self) {
        // The server may be gone already; there is nothing left to clean up then.
        Command::new("tmux")
            .args(["-L", self.0, "kill-server"])
            .output()
            .ok();
    }
}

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
    let _tmux = Tmux("fc-probe-h-test");
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let reply = RegisterReply {
        session_epoch: 1,
        heartbeat_s: 3600,
        usage_probe_pool: "subscription:t".into(),
        ..RegisterReply::default()
    };
    let mut link = core.reply(reply).await;

    let seen = link.until(|b| matches!(b, Body::UsageProbe(_))).await;
    let Some(Body::UsageProbe(first)) = seen.last().unwrap().body.clone() else {
        unreachable!()
    };
    assert_eq!(
        first,
        UsageProbe {
            pool: "subscription:t".into(),
            state: State::Down as i32,
            detail: "claude asks \"Trust this repository? /srv/some-repo\" and the probe trusts \
                     only its own folder: put state_dir outside a git repository"
                .into(),
        }
    );
    assert!(
        !host.dir.path().join("state/probe/answered").exists(),
        "no key reached the dialog"
    );
}
