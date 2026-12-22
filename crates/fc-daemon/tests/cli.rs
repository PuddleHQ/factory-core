//! The `factory-daemon` command line: its modes' argument errors, the
//! credential helper's no-op operations, and the log line format.

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use common::*;

const DAEMON: &str = env!("CARGO_BIN_EXE_factory-daemon");

#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn daemon(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(DAEMON)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A mode that fails before reading its stdin closes the pipe early.
    child.stdin.take().unwrap().write_all(stdin).ok();
    child.wait_with_output().unwrap()
}

fn outcome(o: &Output) -> (Option<i32>, String, String) {
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

const USAGE: &str = "Error: usage: factory-daemon run --config <file> | git-credential --socket <s> \
                     --job <id> --attempt <n> <op> | mcp --socket <s> --job <id> --attempt <n>\n";

#[test]
fn a_mode_with_missing_or_bad_arguments_exits_1_with_the_reason() {
    let none = Some(1);
    assert_eq!(
        [
            outcome(&daemon(&[], b"")),
            outcome(&daemon(&["serve"], b"")),
            outcome(&daemon(&["run"], b"")),
            outcome(&daemon(&["run", "--config"], b"")),
            outcome(&daemon(&["git-credential", "--attempt", "x", "get"], b"")),
            outcome(&daemon(&["mcp", "--socket", "/s"], b"")),
        ],
        [
            (none, String::new(), USAGE.to_owned()),
            (none, String::new(), USAGE.to_owned()),
            (none, String::new(), "Error: missing --config\n".to_owned()),
            (none, String::new(), "Error: missing --config\n".to_owned()),
            (
                none,
                String::new(),
                "Error: --attempt\n\nCaused by:\n    invalid digit found in string\n".to_owned()
            ),
            (none, String::new(), "Error: missing --attempt\n".to_owned()),
        ]
    );
}

#[test]
fn the_credential_helper_answers_only_get_and_fails_without_the_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("cred.sock").display().to_string();
    let helper = |op: &str| {
        let args = [
            "git-credential",
            "--socket",
            &socket,
            "--job",
            "J-1",
            "--attempt",
            "1",
            op,
        ];
        outcome(&daemon(&args, b"protocol=https\nhost=github.com\n\n"))
    };
    assert_eq!(
        [helper("store"), helper("erase"), helper("get")],
        [
            (Some(0), String::new(), String::new()),
            (Some(0), String::new(), String::new()),
            (
                Some(1),
                String::new(),
                "Error: No such file or directory (os error 2)\n".to_owned()
            ),
        ]
    );
}

#[test]
fn the_mcp_server_fails_on_a_stdin_that_is_not_text() {
    let o = daemon(
        &[
            "mcp",
            "--socket",
            "/nonexistent/mcp.sock",
            "--job",
            "J-1",
            "--attempt",
            "1",
        ],
        b"\xff\xfe\n",
    );
    assert_eq!(
        outcome(&o),
        (
            Some(1),
            String::new(),
            "Error: stream did not contain valid UTF-8\n".to_owned()
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_log_line_starts_with_its_utc_time_in_milliseconds() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let from = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    let to = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    let boot = format!("] boot {}", reg.boot_id);
    let line = log
        .lines()
        .find(|l| l.ends_with(&boot))
        .unwrap_or_else(|| panic!("no boot line in {log}"));
    let stamp = line.strip_suffix(&boot).unwrap().strip_prefix('[').unwrap();
    let (secs, millis) = stamp.split_once('.').unwrap();
    assert!(
        (from..=to).contains(&secs.parse().unwrap()),
        "{secs} not in {from}..={to}"
    );
    assert!(
        millis.len() == 3 && millis.parse::<u16>().is_ok(),
        "{millis}"
    );
}
