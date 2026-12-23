//! The end of the usage probe's session: with a daemon that stops on
//! purpose, and with the next start after a crash (flow 5 §1.6, F5-J77).
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use fc_proto::hostlink::v1::RegisterReply;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

fn script(path: PathBuf, text: &str) -> PathBuf {
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Writes its pid beside the settings file it is given, and takes no prompt.
const CLAUDE: &str = "#!/bin/bash\n\
    pid=$(dirname \"$2\")/pid\n\
    echo $$ > \"$pid.tmp\" && mv \"$pid.tmp\" \"$pid\"\n\
    echo usage-probe\n\
    while IFS= read -r line; do :; done\n";

/// A core and a host whose probe runs `CLAUDE`. Every host here has the same
/// host name.
async fn host(scripts: &Path) -> (Core, Host) {
    let core = Core::start().await;
    let claude = script(scripts.join("claude"), CLAUDE);
    let host = Host::with_config(
        &core,
        &format!("[probe]\ncommand = \"{}\"\n", claude.display()),
    );
    (core, host)
}

/// Starts a daemon of `host` and waits for its probe's `claude`, whose pid
/// it returns.
async fn probing(core: &mut Core, host: &Host) -> (Daemon, i32) {
    let pid = host.dir.path().join("state/probe/pid");
    std::fs::remove_file(&pid).ok();
    let daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let reply = RegisterReply {
        usage_probe_pool: "subscription:t".into(),
        ..register_reply(1)
    };
    core.reply(reply).await;
    assert!(eventually(|| pid.exists()).await, "the probe starts claude");
    let pid = std::fs::read_to_string(&pid).unwrap().trim().parse();
    (daemon, pid.unwrap())
}

/// Sends `signal` to `daemon`, and returns its exit code.
async fn stopped(daemon: &mut Daemon, signal: Signal) -> Option<i32> {
    let pid = i32::try_from(daemon.0.id()).unwrap();
    kill(Pid::from_raw(pid), signal).unwrap();
    gone(pid).await;
    daemon.0.wait().unwrap().code()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_stops_ends_its_probe_and_not_the_one_of_its_namesake() {
    let scripts = tempfile::tempdir().unwrap();
    let (mut core_a, a) = host(scripts.path()).await;
    let (mut core_b, b) = host(scripts.path()).await;
    let (_tmux_a, _tmux_b) = (a.probe_tmux(), b.probe_tmux());
    let (mut daemon_a, claude_a) = probing(&mut core_a, &a).await;
    let (mut daemon_b, claude_b) = probing(&mut core_b, &b).await;
    assert!(
        alive(claude_a),
        "the second start left the first probe alone"
    );

    assert_eq!(stopped(&mut daemon_a, Signal::SIGTERM).await, Some(0));
    gone(claude_a).await;
    assert!(alive(claude_b), "the other daemon keeps its probe");

    assert_eq!(stopped(&mut daemon_b, Signal::SIGINT).await, Some(0));
    gone(claude_b).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_a_crashed_daemon_left_is_replaced_by_the_next_start() {
    let scripts = tempfile::tempdir().unwrap();
    let (mut core, host) = host(scripts.path()).await;
    let _tmux = host.probe_tmux();
    let (mut daemon, left) = probing(&mut core, &host).await;
    assert_eq!(stopped(&mut daemon, Signal::SIGKILL).await, None);
    assert!(alive(left), "a crash ends no session");

    let (_daemon, new) = probing(&mut core, &host).await;

    gone(left).await;
    assert!(alive(new));
}

/// A daemon that a stuck tmux held up would run on until somebody kills it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_tmux_does_not_keep_a_daemon_from_stopping() {
    let bin = tempfile::tempdir().unwrap();
    let called = bin.path().join("called");
    script(
        bin.path().join("tmux"),
        &format!("#!/bin/bash\ntouch {}\nexec sleep 60\n", called.display()),
    );
    let mut core = Core::start().await;
    let host = Host::with_config(&core, "[probe]\ncommand = \"/bin/true\"\n");
    let path = std::env::join_paths(
        std::iter::once(bin.path().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let reply = RegisterReply {
        usage_probe_pool: "subscription:t".into(),
        ..register_reply(1)
    };
    core.reply(reply).await;
    assert!(eventually(|| called.exists()).await, "the probe calls tmux");

    let asked = std::time::Instant::now();
    assert_eq!(stopped(&mut daemon, Signal::SIGTERM).await, Some(0));

    assert!(asked.elapsed() < Duration::from_secs(20));
    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    assert!(
        log.contains("the usage probe's session may run on: tmux did not answer in 5s"),
        "{log}"
    );
}

/// The daemon asks `claude` for its version before it links, and that can
/// hang.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_still_asks_claude_for_its_version_stops() {
    let bin = tempfile::tempdir().unwrap();
    let asked = bin.path().join("asked");
    let claude = script(
        bin.path().join("claude"),
        &format!(
            "#!/bin/bash\necho $$ > {0}.tmp && mv {0}.tmp {0}\nexec sleep 600\n",
            asked.display()
        ),
    );
    let core = Core::start().await;
    let host = Host::with_config(
        &core,
        &format!("[runtimes.claude-cli]\nbin = \"{}\"\n", claude.display()),
    );
    let mut daemon = Daemon(host.spawn_daemon(1));
    assert!(eventually(|| asked.exists()).await, "the version is asked");

    let exit = stopped(&mut daemon, Signal::SIGTERM).await;

    let hung = std::fs::read_to_string(&asked).unwrap().trim().parse();
    kill(Pid::from_raw(hung.unwrap()), Signal::SIGKILL).unwrap();
    assert_eq!(exit, None, "the signal itself ends it: no probe runs yet");
}
