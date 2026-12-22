//! The daemon binary against an in-test `HostLink` core over TLS, with the
//! fake runtime and a local bare repo as the remote.

mod common;

use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use fc_proto::hostlink::v1::{
    Ack, Cause, Cleanup, Disposition, FinishedAttempt, KeptPath, Kill, RunningAttempt, core_msg,
    daemon_msg::Body, disposition::Action, runtime_event::Kind,
};
use serde_json::{Value, json};

// ---------- the tests ----------

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario end to end: assign, run, ack, clean up, read in order"
)]
async fn an_assignment_runs_once_and_returns_an_attested_result() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));

    let (reg, auth) = core.register().await;
    assert_eq!(auth, "Bearer host-token-1");
    assert_eq!(
        (reg.host_id.as_str(), reg.protocol_major, reg.tags.clone()),
        ("h-test", 1, vec!["linux".to_owned()])
    );
    assert_eq!(
        reg.runtimes
            .iter()
            .map(|r| (r.runtime.as_str(), r.available, r.slots))
            .collect::<Vec<_>>(),
        vec![("fake", true, 2)]
    );
    assert_eq!((reg.running.len(), reg.last_cmd_seq_applied), (0, 0));
    let boot = reg.boot_id.clone();
    let mut link = core.reply(register_reply(7)).await;
    assert_eq!(link.epoch, "7");

    let script = json!({"spawn_log": host.dir.path().join("spawns.log"), "steps": [
        init("sess-1"),
        assistant("msg-1", "Bash", "tu-1"),
        {"emit": {"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {
            "five_hour": {"utilization": 0.25, "resetsAt": 1_797_790_800u64, "status": "allowed"},
            "seven_day": {"utilization": 0.5, "resetsAt": 1_797_955_200u64, "status": "allowed"}}}}},
        tool_result("tu-1"),
        {"commit_push": {"file": "work.txt", "content": "done\n", "message": "work"}},
        result(&json!({"outcome": "finish"})),
    ]});
    link.send(1, host.assign("J-1", "T-1", &script)).await;
    let msgs = link.until(is_terminal).await;
    assert_eq!(
        shapes(&msgs),
        [
            "accept J-1",
            "started J-1",
            "init sess-1",
            "turn 1 ctx 123",
            "tool_use Bash tu-1",
            "usage 25 50",
            "tool_result tu-1",
            "result J-1",
        ]
    );
    // With the ack of the Assign, wherever it fell, the series has no gap.
    let ack = link.ack(1).await;
    let mut series: Vec<(&str, u64)> = msgs
        .iter()
        .chain([&ack])
        .map(|m| (m.boot_id.as_str(), m.seq))
        .collect();
    series.sort_unstable();
    assert_eq!(
        series,
        (1..=9).map(|s| (boot.as_str(), s)).collect::<Vec<_>>()
    );

    let worktree = host.dir.path().join("work/T-1/a1");
    let Some(Body::Started(started)) = &msgs[1].body else {
        unreachable!()
    };
    assert_eq!(
        (
            started.worktree_path.as_str(),
            started.branch.as_str(),
            started.base_sha.as_str()
        ),
        (
            worktree.to_str().unwrap(),
            "task/T-1",
            host.base_sha.as_str()
        )
    );
    assert_eq!(started.pgid, started.pid);
    let Some(Body::Result(r)) = &msgs[7].body else {
        unreachable!()
    };
    let pushed = host.remote_head("task/T-1");
    assert_ne!(pushed, host.base_sha);
    assert_eq!(
        serde_json::from_slice::<Value>(&r.payload_json).unwrap(),
        json!({"outcome": "finish"})
    );
    let b = r.branch.clone().unwrap();
    assert_eq!(
        (b.branch.as_str(), b.remote_head_sha.as_str()),
        ("task/T-1", pushed.as_str())
    );
    assert_eq!(
        (r.exit.clone().unwrap().code, r.result_resumed),
        (Some(0), false)
    );
    assert_eq!(r.totals.unwrap().output_tokens, 50);
    assert_eq!(host.spawns().len(), 1);

    // The token never reaches the worktree, its git config or the spool.
    let leaks = Command::new("grep")
        .args(["-rl", "ghs-secret-token"])
        .arg(host.dir.path())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&leaks.stdout), "");

    // An ack drops what it covers from the spool.
    link.send(
        0,
        core_msg::Body::Ack(Ack {
            boot_id: boot.clone(),
            seq: 9,
        }),
    )
    .await;
    // The daemon compacts the spool while this reads it: a file listed can
    // be gone (removed, or replaced by a rename) by the time it is read, and
    // then it holds no lines.
    let spool_lines = || -> usize {
        std::fs::read_dir(host.dir.path().join("state/spool"))
            .unwrap()
            .map(|f| match std::fs::read_to_string(f.unwrap().path()) {
                Ok(text) => text.lines().count(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                Err(e) => panic!("the spool reads: {e}"),
            })
            .sum()
    };
    for _ in 0..50 {
        if spool_lines() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(spool_lines(), 0);

    // Done: the clean, pushed worktree is removed (flow 6 §8).
    link.send(
        2,
        core_msg::Body::Cleanup(Cleanup {
            task_id: "T-1".into(),
            paths: vec![],
        }),
    )
    .await;
    let done = link.until(|b| matches!(b, Body::CleanupDone(_))).await;
    let Some(Body::CleanupDone(c)) = &done.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(
        (c.removed.clone(), c.kept.clone()),
        (vec![worktree.display().to_string()], vec![])
    );
    assert!(!worktree.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_killed_mid_run_restarts_without_a_second_spawn_and_replays_its_spool() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let mut first = Daemon(host.spawn_daemon(1));
    let (reg1, _) = core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"spawn_log": host.dir.path().join("spawns.log"), "steps": [
        init("sess-2"),
        {"commit_push": {"file": "wip.txt", "content": "wip\n", "message": "wip"}},
        assistant("msg-1", "Bash", "tu-1"),
        {"hang": true},
    ]});
    link.send(1, host.assign("J-2", "T-2", &script)).await;
    let before = link
        .until(|b| matches!(b, Body::RuntimeEvent(e) if matches!(e.kind, Some(Kind::ToolUse(_)))))
        .await;
    assert_eq!(
        shapes(&before),
        [
            "accept J-2",
            "started J-2",
            "init sess-2",
            "turn 1 ctx 123",
            "tool_use Bash tu-1"
        ]
    );
    let Some(Body::Started(started)) = before[1].body.clone() else {
        unreachable!()
    };
    let cmd_ack = link.ack(1).await;

    // kill -9 mid-run; nothing was acked.
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    drop(link);
    assert!(
        alive(started.pid),
        "the runtime outlives the daemon in its own process group"
    );

    let _second = Daemon(host.spawn_daemon(2));
    let (reg2, _) = core.register().await;
    assert_ne!(reg2.boot_id, reg1.boot_id);
    assert_eq!(
        reg2.running,
        vec![RunningAttempt {
            job_id: "J-2".into(),
            attempt: 1,
            pgid: started.pgid,
            started_at: reg2.running[0].started_at
        }]
    );
    assert_eq!(
        reg2.spool
            .iter()
            .map(|c| (c.boot_id.as_str(), c.last_seq))
            .collect::<Vec<_>>(),
        vec![(reg1.boot_id.as_str(), 6), (reg2.boot_id.as_str(), 0)]
    );
    assert_eq!(reg2.last_cmd_seq_applied, 1);

    let mut reply = register_reply(2);
    reply.dispositions = vec![Disposition {
        job_id: "J-2".into(),
        attempt: 1,
        action: Action::Kill as i32,
    }];
    let mut link = core.reply(reply).await;
    let after = link.until(is_terminal).await;
    // The old series first, byte for byte under its own boot_id, then the
    // disposition's death under the new one.
    assert_eq!(after[..5], before[..]);
    assert_eq!(link.acks, [cmd_ack]);
    assert_eq!(shapes(&after[5..]), ["death J-2 CoreRestart"]);
    assert_eq!(
        (after[5].boot_id.as_str(), after[5].seq),
        (reg2.boot_id.as_str(), 1)
    );
    assert!(
        !alive(started.pid),
        "the disposition KILL ended the orphaned runtime"
    );

    // The core re-sends the Assign: once from its command log (cmd 1) and
    // once as a new command (cmd 2). Neither spawns again.
    link.send(1, host.assign("J-2", "T-2", &script)).await;
    link.send(2, host.assign("J-2", "T-2", &script)).await;
    link.ack(2).await;
    // The replayed ack of the old series, then one per re-sent Assign.
    assert_eq!(shapes(&link.acks), ["cmd_ack 1", "cmd_ack 1", "cmd_ack 2"]);
    let rest = link.quiet_for(Duration::from_secs(3)).await;
    assert_eq!(shapes(&rest), Vec::<String>::new());
    assert_eq!(host.spawns().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kill_ends_a_hung_run_with_the_ordered_cause() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"steps": [init("sess-3"), {"hang": true}]});
    link.send(1, host.assign("J-3", "T-3", &script)).await;
    let msgs = link.until(|b| matches!(b, Body::RuntimeEvent(_))).await;
    let Some(Body::Started(started)) = msgs[1].body.clone() else {
        unreachable!()
    };
    link.send(
        2,
        core_msg::Body::Kill(Kill {
            job_id: "J-3".into(),
            attempt: 1,
            reason: "cancelled".into(),
            grace_s: 2,
        }),
    )
    .await;
    let end = link.until(is_terminal).await;
    assert_eq!(shapes(&end), ["death J-3 Cancelled"]);
    link.ack(2).await;
    let Some(Body::Death(d)) = &end[0].body else {
        unreachable!()
    };
    assert_eq!(d.exit.clone().unwrap().signal, Some(15));
    assert_eq!(d.cause(), Cause::Cancelled);
    assert!(!alive(started.pid));

    // A dirty worktree is kept, never force-deleted.
    std::fs::write(
        std::path::Path::new(&started.worktree_path).join("scratch"),
        "x",
    )
    .unwrap();
    link.send(
        3,
        core_msg::Body::Cleanup(Cleanup {
            task_id: "T-3".into(),
            paths: vec![started.worktree_path.clone()],
        }),
    )
    .await;
    let done = link.until(|b| matches!(b, Body::CleanupDone(_))).await;
    let Some(Body::CleanupDone(c)) = &done.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(
        (c.removed.clone(), c.kept.clone()),
        (
            vec![],
            vec![KeptPath {
                path: started.worktree_path.clone(),
                reason: "dirty tree".into()
            }]
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_without_structured_output_is_resumed_once() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"spawn_log": host.dir.path().join("spawns.log"),
        "steps": [init("sess-4"), assistant("msg-1", "StructuredOutput", "tu-1"), result(&Value::Null)],
        "resume_steps": [init("sess-4"), assistant("msg-2", "StructuredOutput", "tu-2"), result(&json!({"outcome": "finish"}))]});
    link.send(1, host.assign("J-4", "T-4", &script)).await;
    let msgs = link.until(is_terminal).await;
    assert_eq!(
        shapes(&msgs),
        [
            "accept J-4",
            "started J-4",
            "init sess-4",
            "turn 1 ctx 123",
            "tool_use StructuredOutput tu-1",
            "result_resume [\"the run ended `success` without structured_output\"]",
            "init sess-4",
            "turn 2 ctx 123",
            "tool_use StructuredOutput tu-2",
            "result J-4",
        ]
    );
    let Some(Body::Result(r)) = &msgs[9].body else {
        unreachable!()
    };
    assert!(r.result_resumed);
    assert_eq!(r.totals.unwrap().output_tokens, 100);
    let kinds: Vec<String> = host
        .spawns()
        .iter()
        .map(|l| l.split(' ').nth(1).unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["steps", "resume_steps"]);
}

/// Polls `done` every 100 ms for up to 10 s.
async fn eventually(done: impl Fn() -> bool) -> bool {
    for _ in 0..100 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_ends_while_the_core_is_unreachable_is_reported_finished_and_replays_its_result()
{
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    let (reg1, _) = core.register().await;
    let boot = reg1.boot_id.as_str();
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"spawn_log": host.dir.path().join("spawns.log"), "steps": [
        init("sess-5"),
        assistant("msg-1", "Bash", "tu-1"),
        {"sleep_ms": 1500},
        result(&json!({"outcome": "finish"})),
    ]});
    link.send(1, host.assign("J-5", "T-5", &script)).await;
    let before = link
        .until(|b| matches!(b, Body::RuntimeEvent(e) if matches!(e.kind, Some(Kind::ToolUse(_)))))
        .await;
    // Five messages and the ack are in the spool, so the Result will be 7.
    let cmd_ack = link.ack(1).await;

    // The stream drops mid-run, and no Register succeeds until the run has
    // ended: its record says so once the Result is in the spool.
    core.down.store(true, Ordering::SeqCst);
    drop(link);
    let record = host.dir.path().join("state/attempts/J-5.a1.json");
    let ended = || {
        std::fs::read(&record)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|rec| rec["phase"]["phase"] == "ended")
    };
    assert!(
        eventually(ended).await,
        "the run ends while the core is down"
    );
    core.down.store(false, Ordering::SeqCst);

    let (reg2, _) = core.register().await;
    assert_eq!(reg2.boot_id, boot);
    assert_eq!(reg2.running, vec![]);
    assert_eq!(
        reg2.finished,
        vec![FinishedAttempt {
            job_id: "J-5".into(),
            attempt: 1,
            boot_id: boot.into(),
            seq: 7,
        }]
    );

    // Nothing was acked, so the whole series is replayed. The Result comes
    // at the seq the Register named, and nothing runs twice.
    let mut link = core.reply(register_reply(2)).await;
    let replayed = link.until(is_terminal).await;
    assert_eq!(replayed[..5], before[..]);
    assert_eq!(link.acks, [cmd_ack]);
    assert_eq!(shapes(&replayed[5..]), ["result J-5"]);
    assert_eq!((replayed[5].boot_id.as_str(), replayed[5].seq), (boot, 7));
    assert_eq!(host.spawns().len(), 1);

    // Once the Result is acked, the next Register no longer names the attempt.
    link.send(
        0,
        core_msg::Body::Ack(Ack {
            boot_id: boot.into(),
            seq: 7,
        }),
    )
    .await;
    let spool = host.dir.path().join("state/spool");
    // A file compaction removes between the listing and the read is empty.
    let spool_is_empty = || {
        std::fs::read_dir(&spool).unwrap().all(|f| {
            match std::fs::read_to_string(f.unwrap().path()) {
                Ok(text) => text.is_empty(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                Err(e) => panic!("the spool reads: {e}"),
            }
        })
    };
    assert!(
        eventually(spool_is_empty).await,
        "the ack empties the spool"
    );
    drop(link);
    let (reg3, _) = core.register().await;
    assert_eq!((reg3.running, reg3.finished), (vec![], vec![]));
}
