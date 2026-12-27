//! The daemon's side of the `Link` (flow 5 §3.2–§3.5) against an in-test
//! core: commands applied once and in order, the status a held pair is
//! answered with, capacity, directives, token grants, heartbeats and the
//! keep rules of a cleanup.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use common::*;
use fc_proto::hostlink::v1::{
    Accept, Cleanup, CleanupDone, CoreMsg, Directive, Disposition, Interrupt, KeptPath, Kill,
    Reject, RunningAttempt, RuntimeInfo, TokenGrant, TokenRequest, Worktree, core_msg,
    daemon_msg::Body, disposition::Action, reject::Reason,
};
use serde_json::{Value, json};

/// What the daemon's credential socket answers for `job`/a1.
fn credential(host: &Host, job: &str) -> String {
    let mut s = UnixStream::connect(host.dir.path().join("state/cred.sock")).unwrap();
    s.write_all(format!("{job}\n1\n").as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut reply = String::new();
    s.read_to_string(&mut reply).unwrap();
    reply
}

fn password(token: &str) -> String {
    format!("username=x-access-token\npassword={token}\n")
}

fn grant(job: &str, token: &str) -> core_msg::Body {
    core_msg::Body::TokenGrant(TokenGrant {
        job_id: job.into(),
        attempt: 1,
        token: token.into(),
        expires_at: None,
    })
}

/// Writes a ledger record before the daemon starts, as an earlier run of it
/// would have left it.
fn record(host: &Host, job: &str, task: &str, phase: &Value) {
    let dir = host.dir.path().join("state/attempts");
    std::fs::create_dir_all(&dir).unwrap();
    let rec =
        json!({"key": {"job_id": job, "attempt": 1}, "task_id": task, "repo": "", "phase": phase});
    std::fs::write(dir.join(format!("{job}.a1.json")), rec.to_string()).unwrap();
}

fn placed(host: &Host, task: &str) -> Value {
    json!({"worktree": host.dir.path().join(format!("work/{task}/a1")), "branch": format!("task/{task}"), "base_sha": host.base_sha})
}

fn hang(session: &str) -> Value {
    json!({"steps": [init(session), {"hang": true}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_apply_once_in_order_and_a_gap_ends_the_session() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    // A message without a body is no command: the next command is still 1.
    link.out
        .send(Ok(CoreMsg {
            cmd_seq: 1,
            body: None,
        }))
        .await
        .unwrap();
    link.send(1, grant("J-607", "tok-1")).await;
    link.ack(1).await;
    assert_eq!(credential(&host, "J-607"), password("tok-1"));

    // A command applied before is acked again and not applied again.
    link.send(1, grant("J-607", "tok-2")).await;
    link.send(
        2,
        core_msg::Body::Interrupt(Interrupt {
            job_id: "J-607".into(),
            attempt: 1,
        }),
    )
    .await;
    link.ack(2).await;
    assert_eq!(shapes(&link.acks), ["cmd_ack 1", "cmd_ack 1", "cmd_ack 2"]);
    assert_eq!(credential(&host, "J-607"), password("tok-1"));

    // Each credential asked for spools a token request. Both are read here,
    // before the gap: the gap ends the session, and with it the task that
    // ships the spool, so a request still unsent then waits for the next link.
    let request = Body::TokenRequest(TokenRequest {
        job_id: "J-607".into(),
        attempt: 1,
    });
    for _ in 0..2 {
        assert_eq!(link.next().await.unwrap().body, Some(request.clone()));
    }

    // Command 4 after 2: the daemon drops the session and registers again
    // with the last command it applied.
    link.send(4, grant("J-607", "tok-4")).await;
    let (reg, _) = core.register().await;
    assert_eq!(reg.last_cmd_seq_applied, 2);
    assert_eq!(credential(&host, "J-607"), password("tok-1"));
    // The request asked after the gap is not the old link's to carry.
    assert_eq!(link.quiet_for(Duration::from_secs(1)).await, []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_pair_is_answered_with_its_recorded_status_and_never_runs_again() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    record(
        &host,
        "J-610",
        "T-10",
        &json!({"phase": "rejected", "reason": Reason::DiskFull as i32, "detail": "disk full"}),
    );
    record(
        &host,
        "J-611",
        "T-11",
        &json!({"phase": "ended", "placed": null}),
    );
    record(
        &host,
        "J-612",
        "T-12",
        &json!({"phase": "accepted", "placed": placed(&host, "T-12")}),
    );
    record(
        &host,
        "J-613",
        "T-13",
        &json!({"phase": "started", "placed": placed(&host, "T-13"),
            "pgid": 999_999, "pid": 999_999, "started_at_ms": 1_797_000_000_250u64}),
    );
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    // Only the live pairs are running; one not started has no pgid.
    assert_eq!(
        reg.running,
        vec![
            RunningAttempt {
                job_id: "J-612".into(),
                attempt: 1,
                pgid: 0,
                started_at: None,
            },
            RunningAttempt {
                job_id: "J-613".into(),
                attempt: 1,
                pgid: 999_999,
                started_at: Some(prost_types::Timestamp {
                    seconds: 1_797_000_000,
                    nanos: 250_000_000,
                }),
            },
        ]
    );
    let mut link = core.reply(register_reply(1)).await;

    link.send(1, grant("J-611", "tok-old")).await;
    link.send(2, host.assign("J-610", "T-10", &hang("s-10")))
        .await;
    link.send(3, host.assign("J-611", "T-11", &hang("s-11")))
        .await;
    link.send(4, host.assign("J-612", "T-12", &hang("s-12")))
        .await;
    link.ack(4).await;
    let msgs = link.quiet_for(Duration::from_secs(2)).await;
    assert_eq!(
        msgs.into_iter()
            .map(|m| m.body.unwrap())
            .collect::<Vec<_>>(),
        vec![
            Body::Reject(Reject {
                job_id: "J-610".into(),
                attempt: 1,
                reason: Reason::DiskFull as i32,
                detail: "disk full".into(),
            }),
            Body::Accept(Accept {
                job_id: "J-612".into(),
                attempt: 1,
            }),
        ]
    );
    // The Assign's token reaches a live pair, not an ended one.
    assert_eq!(credential(&host, "J-612"), password("ghs-secret-token"));
    assert_eq!(credential(&host, "J-611"), password("tok-old"));
    assert_eq!(host.spawns(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_assign_beyond_max_jobs_is_rejected_and_a_running_pair_gets_directives_and_kills() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    link.send(1, host.assign("J-601", "T-1", &hang("s-1")))
        .await;
    link.until(|b| matches!(b, Body::RuntimeEvent(_))).await;
    link.send(2, host.assign("J-602", "T-2", &hang("s-2")))
        .await;
    let second = link.until(|b| matches!(b, Body::RuntimeEvent(_))).await;
    link.send(3, host.assign("J-603", "T-3", &hang("s-3")))
        .await;
    assert_eq!(
        link.next().await.unwrap().body.unwrap(),
        Body::Reject(Reject {
            job_id: "J-603".into(),
            attempt: 1,
            reason: Reason::Capacity as i32,
            detail: "2 of 2 jobs running".into(),
        })
    );
    // The rejected pair got no token.
    link.send(4, grant("J-609", "tok-9")).await;
    link.ack(4).await;

    // A running pair re-assigned is answered Accept and Started again.
    link.send(5, host.assign("J-602", "T-2", &hang("s-2")))
        .await;
    let bodies = |ms: &[fc_proto::hostlink::v1::DaemonMsg]| -> Vec<Body> {
        ms.iter().map(|m| m.body.clone().unwrap()).collect()
    };
    let again = link.until(|b| matches!(b, Body::Started(_))).await;
    assert_eq!(bodies(&again), bodies(&second[..2]));

    link.send(
        6,
        core_msg::Body::Directive(Directive {
            job_id: "J-601".into(),
            attempt: 1,
            text: "stop and commit".into(),
            ..Directive::default()
        }),
    )
    .await;
    let delivered = link.next().await.unwrap();
    assert_eq!(
        shape(&delivered),
        "DirectiveDelivered(DirectiveDelivered { channel: \"stdin\" })"
    );

    // Kill grace 0 is the default grace, which the hung run's SIGTERM ends.
    link.send(
        7,
        core_msg::Body::Kill(Kill {
            job_id: "J-601".into(),
            attempt: 1,
            reason: "superseded".into(),
            grace_s: 0,
        }),
    )
    .await;
    let end = link.until(is_terminal).await;
    let Some(Body::Death(d)) = &end.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(
        (d.job_id.as_str(), d.cause(), d.exit.clone().unwrap().signal),
        ("J-601", fc_proto::hostlink::v1::Cause::Cancelled, Some(15))
    );
    // The directive and the kill of a pair this daemon does not run do nothing.
    for (seq, body) in [
        (
            8,
            core_msg::Body::Directive(Directive {
                job_id: "J-601".into(),
                attempt: 1,
                text: "too late".into(),
                ..Directive::default()
            }),
        ),
        (
            9,
            core_msg::Body::Kill(Kill {
                job_id: "J-699".into(),
                attempt: 1,
                reason: "cancelled".into(),
                grace_s: 1,
            }),
        ),
    ] {
        link.send(seq, body).await;
    }
    link.ack(9).await;
    assert_eq!(link.quiet_for(Duration::from_secs(1)).await, vec![]);

    // The test ends its other hung run, which would outlive the daemon.
    link.send(
        10,
        core_msg::Body::Kill(Kill {
            job_id: "J-602".into(),
            attempt: 1,
            reason: "superseded".into(),
            grace_s: 0,
        }),
    )
    .await;
    link.until(is_terminal).await;
}

/// What a command names becomes a path, an argument of git and part of a
/// shell command. One that could leave its directory or read as an option is
/// refused, and acked so the core does not send it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_names_a_path_or_an_option_is_refused_and_acked() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let outside = host.dir.path().join("state/escape.a1.json");
    let script = hang("s-1");
    let assign = |job: &str, task: &str, change: fn(&mut Worktree)| {
        let core_msg::Body::Assign(mut a) = host.assign(job, task, &script) else {
            unreachable!()
        };
        change(a.worktree.as_mut().unwrap());
        core_msg::Body::Assign(a)
    };
    let rejected = |job: &str, detail: &str| {
        Body::Reject(Reject {
            job_id: job.into(),
            attempt: 1,
            reason: Reason::Other as i32,
            detail: detail.into(),
        })
    };
    let rule = "must be letters, digits, '-', '_' or '.', starting with a letter or a digit";
    let no_branch = "is not a branch name the factory takes";

    link.send(1, assign("../escape", "T-1", |_| {})).await;
    link.send(2, assign("J-2", "..", |_| {})).await;
    link.send(
        3,
        assign("J-3", "T-3", |wt| wt.branch = "--upload-pack=x".into()),
    )
    .await;
    link.send(
        4,
        assign("J-4", "T-4", |wt| wt.base_branch = "main/../x".into()),
    )
    .await;
    link.send(
        5,
        assign("J-5", "T-5", |wt| wt.start_from_sha = "-f".into()),
    )
    .await;
    link.send(6, assign("J-6'x", "T-6", |_| {})).await;
    let mut refusals = Vec::new();
    for _ in 0..6 {
        refusals.push(link.next().await.unwrap().body.unwrap());
    }
    for (seq, job) in [(7, "../escape"), (8, "J-8")] {
        let kill = Kill {
            job_id: job.into(),
            attempt: 1,
            ..Kill::default()
        };
        link.send(seq, core_msg::Body::Kill(kill)).await;
    }
    let cleanup = Cleanup {
        task_id: "../escape".into(),
        paths: vec![],
    };
    link.send(9, core_msg::Body::Cleanup(cleanup)).await;
    link.send(10, grant("a/b", "tok")).await;
    link.ack(10).await;

    assert_eq!(
        refusals,
        [
            rejected("../escape", &format!("job_id \"../escape\" {rule}")),
            rejected("J-2", &format!("task_id \"..\" {rule}")),
            rejected(
                "J-3",
                &format!("branch \"--upload-pack=x\" {no_branch}: it starts with '-'")
            ),
            rejected(
                "J-4",
                &format!(
                    "base_branch \"main/../x\" {no_branch}: it has a part between '/' that is \
                     empty, starts with '.' or ends with '.lock'"
                )
            ),
            rejected("J-5", "start_from_sha \"-f\" is not a commit id"),
            rejected("J-6'x", &format!("job_id \"J-6'x\" {rule}")),
        ]
    );
    // Every one was acked, and none left a record or answered anything more.
    assert_eq!(link.acks.len(), 10);
    assert_eq!(link.quiet_for(Duration::from_millis(300)).await.len(), 0);
    assert!(!outside.exists());
    assert_eq!(
        std::fs::read_dir(host.dir.path().join("state/attempts"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_zero_heartbeat_interval_beats_every_second_with_the_runtimes() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    let mut reply = register_reply(1);
    reply.heartbeat_s = 0;
    let mut link = core.reply(reply).await;
    let beats = link.until(|b| matches!(b, Body::Heartbeat(_))).await;
    let Some(Body::Heartbeat(beat)) = &beats.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(beat.runtimes, reg.runtimes);
    assert!(beat.load.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adopt_disposition_kills_the_orphan_as_a_kill_does() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    record(
        &host,
        "J-620",
        "T-20",
        &json!({"phase": "accepted", "placed": placed(&host, "T-20")}),
    );
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut reply = register_reply(1);
    reply.dispositions = vec![Disposition {
        job_id: "J-620".into(),
        attempt: 1,
        action: Action::Adopt as i32,
    }];
    let mut link = core.reply(reply).await;
    let end = link.until(is_terminal).await;
    assert_eq!(shapes(&end), ["death J-620 CoreRestart"]);
    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    assert!(
        log.contains("ADOPT of J-620/a1 is not supported; killing"),
        "{log}"
    );
}

fn kept(path: &Path, reason: &str) -> KeptPath {
    KeptPath {
        path: path.display().to_string(),
        reason: reason.into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_keeps_what_is_outside_the_work_root_and_waits_for_what_still_runs() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    record(
        &host,
        "J-630",
        "T-30",
        &json!({"phase": "accepted", "placed": placed(&host, "T-30")}),
    );
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let work = host.dir.path().join("work");
    let outside = host.dir.path().join("seed");
    let escaping = work.join("../seed");
    let gone = work.join("T-31/a1");

    let cleanup = |task: &str, paths: Vec<String>| {
        core_msg::Body::Cleanup(Cleanup {
            task_id: task.into(),
            paths,
        })
    };
    link.send(1, cleanup("T-30", vec![])).await;
    link.send(
        2,
        cleanup(
            "T-31",
            vec![
                outside.display().to_string(),
                escaping.display().to_string(),
                gone.display().to_string(),
            ],
        ),
    )
    .await;
    let of_the_other = link.next().await.unwrap().body;
    let while_it_runs = link.quiet_for(Duration::from_secs(1)).await;
    let kill = Kill {
        job_id: "J-630".into(),
        attempt: 1,
        reason: "superseded".into(),
        ..Kill::default()
    };
    link.send(3, core_msg::Body::Kill(kill)).await;
    let end = link.until(|b| matches!(b, Body::CleanupDone(_))).await;

    let done = |task: &str, removed: &Path, kept: Vec<KeptPath>| {
        Some(Body::CleanupDone(CleanupDone {
            task_id: task.into(),
            removed: vec![removed.display().to_string()],
            kept,
        }))
    };
    let both_outside = [&outside, &escaping].map(|p| kept(p, "outside the work root"));
    assert_eq!(of_the_other, done("T-31", &gone, both_outside.into()));
    assert_eq!(while_it_runs, []);
    assert_eq!(shapes(&end[..end.len() - 1]), ["death J-630 Cancelled"]);
    // The placement of the attempt was cut off, so its directory is not there.
    assert_eq!(
        end.last().unwrap().body,
        done("T-30", &work.join("T-30/a1"), vec![])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_whose_ledger_is_unreadable_reports_nothing() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let attempts = host.dir.path().join("state/attempts");
    std::fs::write(attempts.join("J-640.a1.json"), "not json").unwrap();
    let cleanup = core_msg::Body::Cleanup(Cleanup {
        task_id: "T-40".into(),
        paths: vec![],
    });
    link.send(1, cleanup.clone()).await;
    link.ack(1).await;
    assert_eq!(link.quiet_for(Duration::from_secs(1)).await, vec![]);

    std::fs::remove_file(attempts.join("J-640.a1.json")).unwrap();
    link.send(2, cleanup).await;
    let Some(Body::CleanupDone(c)) = link.next().await.unwrap().body else {
        panic!("a CleanupDone")
    };
    assert_eq!(
        (c.task_id.as_str(), c.removed, c.kept),
        ("T-40", vec![], vec![])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_tree_git_cannot_remove_is_kept_with_the_reason() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let clone = host.dir.path().join("work/T-50/a1");
    git(
        host.dir.path(),
        &[
            "clone",
            "-q",
            &host.remote.to_string_lossy(),
            &clone.to_string_lossy(),
        ],
    );

    link.send(
        1,
        core_msg::Body::Cleanup(Cleanup {
            task_id: "T-50".into(),
            paths: vec![clone.display().to_string()],
        }),
    )
    .await;
    let Some(Body::CleanupDone(c)) = link.next().await.unwrap().body else {
        panic!("a CleanupDone")
    };
    assert_eq!((c.task_id.as_str(), c.removed), ("T-50", vec![]));
    // The pair has no record, so its repo is unknown and git looks for a
    // mirror that is not there.
    let mirror = host.dir.path().join("mirrors/.git");
    let reason = format!(
        "remove failed: git worktree move {c} {c}.gone in {m}: fatal: cannot change to '{m}': No such file or directory",
        c = clone.display(),
        m = mirror.display()
    );
    assert_eq!(c.kept, vec![kept(&clone, &reason)]);
    assert!(clone.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_path_that_is_taken_is_logged_and_the_link_still_runs() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    std::fs::create_dir_all(host.dir.path().join("state/cred.sock/x")).unwrap();
    std::fs::create_dir_all(host.dir.path().join("state/mcp.sock/x")).unwrap();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    link.send(1, grant("J-601", "tok-1")).await;
    link.ack(1).await;

    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    let errors: Vec<&str> = log
        .lines()
        .filter_map(|l| l.split_once("] ").map(|(_, msg)| msg))
        .filter(|msg| msg.contains("socket"))
        .collect();
    let mut errors = errors;
    errors.sort_unstable();
    assert_eq!(
        errors,
        [
            "credential socket: Address already in use (os error 98)",
            "mcp socket: Address already in use (os error 98)",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_other_user_can_read_the_state_and_the_mirrors() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let mirrors = host.dir.path().join("mirrors");
    std::fs::create_dir(&mirrors).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&mirrors, mode).unwrap();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;

    for dir in [host.dir.path().join("state"), mirrors] {
        let mode = std::fs::metadata(&dir).unwrap().permissions();
        let mode = std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777;
        assert_eq!(mode, 0o700, "{}", dir.display());
    }
}

#[test]
fn a_folder_whose_mode_cannot_be_set_stops_the_daemon_and_is_named() {
    for of_another in ["state_dir", "mirror_root"] {
        assert_eq!(
            said_with_a_folder_of_another(of_another),
            "Error: setting the mode of /proc/self to 0700\n\nCaused by:\n    Operation not permitted (os error 1)\n"
        );
    }
}

/// What a daemon says that ends at once, because it cannot change the folder `setting`.
fn said_with_a_folder_of_another(setting: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("daemon.toml");
    let d = dir.path().display();
    let folder = |name: &str| {
        if name == setting {
            "/proc/self".to_owned()
        } else {
            format!("{d}/{name}")
        }
    };
    let text = format!(
        "core_url = \"https://localhost:1\"\nca_cert = \"{d}/ca.pem\"\nhost_id = \"h-test\"\n\
         host_token_file = \"{d}/host.token\"\nwork_root = \"{d}/work\"\nstate_dir = \"{}\"\n\
         mirror_root = \"{}\"\n",
        folder("state_dir"),
        folder("mirror_root")
    );
    std::fs::write(&config, text).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
        .args(["run", "--config"])
        .arg(&config)
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    String::from_utf8(out.stderr).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_runtime_registers_as_its_adapter_detects_it() {
    let mut core = Core::start().await;
    let fake = env!("CARGO_BIN_EXE_fc-fake-runtime");
    let host = Host::with_config(
        &core,
        &format!(
            "[runtimes.fake]\nbin = \"{fake}\"\nslots = 2\n\
             [runtimes.claude-cli]\nbin = \"/nonexistent/claude\"\nslots = 1\n"
        ),
    );
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    assert_eq!(
        reg.runtimes,
        vec![
            RuntimeInfo {
                runtime: "claude-cli".into(),
                version: String::new(),
                available: false,
                slots: 1,
                probe_detail: "claude not found".into(),
            },
            RuntimeInfo {
                runtime: "fake".into(),
                version: "fake".into(),
                available: true,
                slots: 2,
                probe_detail: fake.into(),
            },
        ]
    );
}

/// F5-J7: at each new session the daemon looks again for a `claude` that it had not.
#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_comes_later_is_in_a_heartbeat_of_the_next_session() {
    let mut core = Core::start().await;
    let bin = tempfile::tempdir().unwrap();
    let claude = bin.path().join("claude");
    let config = format!("[runtimes.claude-cli]\nbin = \"{}\"\n", claude.display());
    let host = Host::with_config(&core, &config);
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg, _) = core.register().await;
    assert!(!reg.runtimes[0].available);
    std::fs::write(&claude, "#!/bin/sh\necho 2.1.353\n").unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&claude, executable).unwrap();

    let mut reply = register_reply(1);
    reply.heartbeat_s = 1;
    let mut link = core.reply(reply).await;
    let has_claude =
        |body: &Body| matches!(body, Body::Heartbeat(beat) if beat.runtimes[0].available);
    let beats = link.until(has_claude).await;

    let Some(Body::Heartbeat(beat)) = &beats.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(beat.runtimes[0].version, "2.1.353");
}

/// F5-J53: the daemon reads a command of up to `link::MESSAGE_MAX`, four
/// times the default of gRPC. One over it ends the session unapplied, and
/// the core sends it again in the next one.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_over_the_default_of_grpc_is_applied_and_one_over_the_limit_ends_the_session() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let directive = |bytes: usize| {
        core_msg::Body::Directive(Directive {
            job_id: "J-1".into(),
            attempt: 1,
            kind: 0,
            text: "x".repeat(bytes),
        })
    };

    link.send(1, directive(5_000_000)).await;
    link.ack(1).await;
    link.send(2, directive(17_000_000)).await;

    let (reg, _) = core.register().await;
    assert_eq!(reg.last_cmd_seq_applied, 1);
}
