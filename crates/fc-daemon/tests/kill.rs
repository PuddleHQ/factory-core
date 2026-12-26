//! The kill points of the daemon: which jobs they hit, and what a daemon that
//! dies at each one leaves for the next.
#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::Command;

use common::*;
use fc_daemon::kill;
use fc_proto::hostlink::v1::{
    Cleanup, Disposition, RegisterRequest, core_msg, daemon_msg::Body, disposition::Action,
};
use serde_json::json;

/// A point without the kind of the job, and one of the core, are unknown too.
#[test]
fn an_unknown_kill_point_fails_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("daemon.toml");
    let text = format!(
        "core_url = \"https://localhost:1\"\nca_cert = \"/ca\"\nhost_id = \"h\"\n\
         host_token_file = \"/t\"\nstate_dir = \"{d}/state\"\nwork_root = \"{d}/work\"\n\
         mirror_root = \"{d}/mirrors\"\n",
        d = dir.path().display()
    );
    std::fs::write(&config, text).unwrap();
    for unknown in ["accept-before-spawn", "review:assign-before-send"] {
        let out = Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
            .args(["run", "--config"])
            .arg(&config)
            .env(kill::ENV, unknown)
            .output()
            .unwrap();
        assert_eq!(
            (out.status.code(), String::from_utf8(out.stderr).unwrap()),
            (
                Some(1),
                format!(
                    "Error: FC_KILL_AT={unknown} is not a kill point of the daemon; known: \
                     review:placement-after-fetch, review:accept-before-spawn, \
                     review:turn-after-spool, review:result-after-spool, \
                     review:cleanup-half-done, worker:placed-before-accept, \
                     worker:accept-before-spawn, decision-drafter:placed-before-accept, \
                     decision-drafter:accept-before-spawn\n"
                )
            )
        );
        assert!(!dir.path().join("state").exists());
    }
}

/// A job that judges the head of `change`, or one that works on a branch.
fn job(host: &Host, id: &str, judges: Option<&str>) -> core_msg::Body {
    let script = json!({"steps": [
        init("s"),
        assistant("m", "Read", "tu"),
        result(&json!({"verdict": "pass"})),
    ]});
    let mut body = host.assign(id, id, &script);
    if let (core_msg::Body::Assign(assign), Some(head)) = (&mut body, judges) {
        "review".clone_into(&mut assign.kind);
        let worktree = assign.worktree.as_mut().unwrap();
        worktree.branch = String::new();
        head.clone_into(&mut worktree.start_from_sha);
        worktree.judged_head = true;
    }
    body
}

/// What a daemon that died left of the review `id`, for the next one to find:
/// what that one reports of it, the checkout, the diff, and the run's own files.
fn left(host: &Host, id: &str, register: &RegisterRequest) -> Vec<&'static str> {
    let there = |path: String| host.dir.path().join(path).exists();
    let found = [
        ("running", register.running.iter().any(|r| r.job_id == id)),
        ("finished", register.finished.iter().any(|f| f.job_id == id)),
        ("checkout", there(format!("work/{id}/a1/head/.git"))),
        ("diff", there(format!("work/{id}/a1/base.diff"))),
        ("run", there(format!("state/runs/{id}.a1"))),
    ];
    let found = found.into_iter().filter(|(_, is_there)| *is_there);
    found.map(|(what, _)| what).collect()
}

/// Each daemon runs a worker to its end first, and then dies in the review.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_dies_at_its_point_in_a_review_and_not_in_the_run_of_a_worker() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let seed = host.dir.path().join("seed");
    std::fs::write(seed.join("NEWS"), "x\n").unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "news"]);
    git(&seed, &["push", "-q", "origin", "HEAD:refs/heads/change"]);
    let head = git(&seed, &["rev-parse", "HEAD"]);

    let mut found = Vec::new();
    let mut died_in: Option<String> = None;
    let points = kill::POINTS.iter().copied();
    let of_a_review = points.filter(|point| point.starts_with("review:"));
    let ends = of_a_review.map(Some).chain([None]);
    for (n, point) in (1..).zip(ends) {
        let armed = Path::new(point.unwrap_or_default());
        let mut daemon = Daemon(host.spawn_daemon_in(n, &[(kill::ENV, armed)]));
        let (register, _) = core.register().await;
        if let Some(id) = &died_in {
            found.push(left(&host, id, &register));
        }
        let mut reply = register_reply(n.into());
        for run in &register.running {
            reply.dispositions.push(Disposition {
                job_id: run.job_id.clone(),
                attempt: run.attempt,
                action: Action::Kill as i32,
            });
        }
        let Some(point) = point else { break };
        let mut link = core.reply(reply).await;
        let seq = register.last_cmd_seq_applied;
        let (worker, review) = (format!("J-{n}1"), format!("J-{n}2"));
        link.send(seq + 1, job(&host, &worker, None)).await;
        link.until(|b| matches!(b, Body::Result(r) if r.job_id == worker))
            .await;
        assert_eq!(daemon.0.try_wait().unwrap(), None, "{point}: the worker");
        link.send(seq + 2, job(&host, &review, Some(&head))).await;
        if point.contains("cleanup") {
            link.until(|b| matches!(b, Body::Result(r) if r.job_id == review))
                .await;
            let task_id = review.clone();
            let paths = Vec::new();
            let cleanup = core_msg::Body::Cleanup(Cleanup { task_id, paths });
            link.send(seq + 3, cleanup).await;
        }
        assert!(
            eventually(|| daemon.0.try_wait().unwrap().is_some()).await,
            "no death at {point}"
        );
        assert_eq!(daemon.0.wait().unwrap().signal(), Some(6));
        let log = host.dir.path().join(format!("daemon-{n}.log"));
        let log = std::fs::read_to_string(log).unwrap();
        assert!(log.ends_with(&format!("kill point {point}\n")), "{log}");
        died_in = Some(review);
    }

    // This core acks nothing, so the last two results are still in the spool.
    let expected: [&[&str]; 5] = [
        &["running", "checkout"],
        &["running", "checkout", "diff"],
        &["running", "checkout", "diff", "run"],
        &["running", "finished", "checkout", "diff", "run"],
        &["finished", "run"],
    ];
    assert_eq!(found, expected);
    // The job's own directory is what the cleanup had still to remove.
    assert!(host.dir.path().join("work/J-52").exists());
}

/// The run of attempt 1 takes a second to end on its SIGTERM. The core sends
/// attempt 2 together with the kill, as it does after a `Register`.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_attempt_starts_after_the_run_that_a_dead_daemon_left_has_ended() {
    let mut core = Core::start().await;
    let dir = tempfile::tempdir().unwrap();
    let (bin, pid_file) = (dir.path().join("runtime.sh"), dir.path().join("pid"));
    let script = format!(
        "#!/bin/sh\ncase $PWD in */a1*) trap 'sleep 1; exit' TERM; echo $$ > {pid}.tmp; \
         mv {pid}.tmp {pid}; n=0; while [ $n -lt 1800 ]; do n=$((n + 1)); sleep 0.1; done;; esac\n",
        pid = pid_file.display()
    );
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, Permissions::from_mode(0o755)).unwrap();
    let runtime = format!("[runtimes.fake]\nbin = \"{}\"\nslots = 2\n", bin.display());
    let host = Host::with_config(&core, &runtime);

    let mut first = Daemon(host.spawn_daemon(1));
    core.register().await;
    let link = core.reply(register_reply(1)).await;
    link.send(1, job(&host, "J-1", None)).await;
    assert!(eventually(|| pid_file.exists()).await);
    let old = std::fs::read_to_string(&pid_file).unwrap();
    first.0.kill().unwrap();
    first.0.wait().unwrap();

    let _second = Daemon(host.spawn_daemon(2));
    core.register().await;
    let mut reply = register_reply(2);
    reply.dispositions.push(Disposition {
        job_id: "J-1".into(),
        attempt: 1,
        action: Action::Kill as i32,
    });
    let mut link = core.reply(reply).await;
    let mut next = job(&host, "J-1", None);
    if let core_msg::Body::Assign(assign) = &mut next {
        assign.attempt = 2;
        assign.token.as_mut().unwrap().attempt = 2;
    }
    link.send(2, next).await;
    link.until(|b| matches!(b, Body::Accept(a) if a.attempt == 2))
        .await;
    assert!(!alive(old.trim().parse().unwrap()));
    let log = std::fs::read_to_string(host.dir.path().join("daemon-2.log")).unwrap();
    assert!(!log.contains("starts beside"), "{log}");
}
