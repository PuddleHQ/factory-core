//! The daemon binary against an in-test `HostLink` core over TLS, with the
//! fake runtime and a local bare repo as the remote.

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use fc_proto::hostlink::v1::{
    Ack, Cause, Cleanup, CleanupDone, Disposition, FinishedAttempt, KeptPath, Kill, RunningAttempt,
    TextFile, core_msg, daemon_msg::Body, disposition::Action, runtime_event::Kind,
};
use serde_json::{Value, json};

// ---------- the tests ----------

/// Flow 8 §3. The daemon does not wait for long without a word.
#[tokio::test(flavor = "multi_thread")]
async fn a_git_that_takes_long_is_named_in_the_log_and_goes_on() {
    let mut core = Core::start().await;
    let fake = env!("CARGO_BIN_EXE_fc-fake-runtime");
    let host = Host::with_top_config(
        &core,
        "repo_url_template = \"https://git.example/{repo}.git\"\n",
        &format!("[runtimes.fake]\nbin = \"{fake}\"\n"),
    );
    let real = Command::new("sh").args(["-c", "command -v git"]).output();
    let real = String::from_utf8(real.unwrap().stdout).unwrap();
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *' clone '*) sleep 15;; esac\n\
         exec {} -c 'url.{}.insteadOf=https://git.example/acme/api.git' \"$@\"\n",
        real.trim(),
        host.remote.display()
    );
    let bin = host.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("git"), script).unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(bin.join("git"), executable).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    let steps = json!({"steps": [init("sess-1"), result(&json!({"outcome": "finish"}))]});
    for (seq, job, task) in [(1, "J-1", "T-1"), (2, "J-2", "T-2")] {
        let mut assign = host.assign(job, task, &steps);
        if let core_msg::Body::Assign(assign) = &mut assign {
            assign.worktree.as_mut().unwrap().repo = "acme/api".into();
        }
        link.send(seq, assign).await;
    }
    for _ in 0..2 {
        let ran = link.until(is_terminal).await;
        assert!(shapes(&ran).last().unwrap().starts_with("result J-"));
    }

    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    let slow = log.lines().filter(|l| l.contains("still runs"));
    let (waits, slow): (Vec<&str>, Vec<&str>) = slow.partition(|l| l.contains("the wait"));
    let ([waits], [slow]) = (&waits[..], &slow[..]) else {
        panic!("{log}");
    };
    // The placement of the other run waits for the same mirror.
    let mirror = host.dir.path().join("mirrors/acme_api.git");
    let wait = format!(
        "] still runs after 10s: the wait for {}, which another placement or cleanup has",
        mirror.display()
    );
    assert!(waits.ends_with(&wait), "{waits}");
    assert!(
        slow.contains("] still runs after 10s: git -c credential"),
        "{slow}"
    );
    let url = " clone --bare https://git.example/acme/api.git ";
    assert!(slow.contains(url), "{slow}");
}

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
        (
            reg.host_id.as_str(),
            (reg.protocol_major, reg.protocol_minor),
            reg.tags.clone()
        ),
        ("h-test", (1, 4), vec!["linux".to_owned()])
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
    eventually(|| spool_lines() == 0).await;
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
    // The daemon is not the parent of the orphan and does not wait for its
    // end. It reports the death after its walks have killed every process that
    // they saw carry the marker. A process that is ending has no environment
    // to read while the kernel still frees its memory.
    gone(started.pid).await;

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
    std::fs::write(Path::new(&started.worktree_path).join("scratch"), "x").unwrap();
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

fn cleanup_of(task: &str, worktree: &str) -> core_msg::Body {
    core_msg::Body::Cleanup(Cleanup {
        task_id: task.into(),
        paths: vec![worktree.into()],
    })
}

fn removed(task: &str, worktree: &str) -> Body {
    Body::CleanupDone(CleanupDone {
        task_id: task.into(),
        removed: vec![worktree.into()],
        kept: vec![],
    })
}

/// Issue 88: a host that was lost comes back with its run alive. It gets the
/// cleanup and the kill together, and the core asks a task's cleanup once.
/// It asks on each stream, so here it asked twice.
#[tokio::test(flavor = "multi_thread")]
async fn the_cleanup_of_a_task_waits_for_its_run_and_then_removes_the_worktree() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let worktree = hung_run(&host, &mut link).await;

    link.send(2, cleanup_of("T-88", &worktree)).await;
    link.send(3, cleanup_of("T-88", &worktree)).await;
    let while_it_runs = link.quiet_for(Duration::from_secs(1)).await;
    let was_there = Path::new(&worktree).join("README").exists();
    let kill = Kill {
        job_id: "J-88".into(),
        attempt: 1,
        reason: "superseded".into(),
        grace_s: 2,
    };
    link.send(4, core_msg::Body::Kill(kill)).await;
    let mut end = Vec::new();
    for _ in 0..3 {
        end.push(link.next().await.unwrap());
    }

    assert_eq!((shapes(&while_it_runs), was_there), (vec![], true));
    assert_eq!(shapes(&end[..1]), ["death J-88 Cancelled"]);
    let answers: Vec<_> = end[1..].iter().map(|m| m.body.clone()).collect();
    assert_eq!(answers, vec![Some(removed("T-88", &worktree)); 2]);
    assert!(!Path::new(&worktree).exists());
}

/// The daemon dies while the cleanup waits for the run. The core has no
/// answer, so it asks the next daemon, which has the kill from its `Register`.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_that_waited_when_the_daemon_died_is_done_by_the_next_one() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let mut first = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let worktree = hung_run(&host, &mut link).await;
    link.send(2, cleanup_of("T-88", &worktree)).await;
    link.ack(2).await;
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    drop(link);

    let _second = Daemon(host.spawn_daemon(2));
    let (register, _) = core.register().await;
    assert_eq!(register.running.len(), 1);
    let mut reply = register_reply(2);
    reply.dispositions = vec![Disposition {
        job_id: "J-88".into(),
        attempt: 1,
        action: Action::Kill as i32,
    }];
    let mut link = core.reply(reply).await;
    link.send(3, cleanup_of("T-88", &worktree)).await;
    let end = link.until(|b| matches!(b, Body::CleanupDone(_))).await;

    assert_eq!(
        shapes(&end[end.len() - 2..end.len() - 1]),
        ["death J-88 CoreRestart"]
    );
    assert_eq!(end.last().unwrap().body, Some(removed("T-88", &worktree)));
    assert!(!Path::new(&worktree).exists());
}

/// A killed process holds its working directory until the kernel has ended
/// it, and nothing asks for a task's cleanup again.
#[tokio::test(flavor = "multi_thread")]
async fn the_cleanup_of_a_task_waits_for_a_process_that_is_about_to_end() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"steps": [init("sess-88"), {"exit": 3}]});
    link.send(1, host.assign("J-88", "T-88", &script)).await;
    let msgs = link.until(is_terminal).await;
    let Some(Body::Started(started)) = msgs[1].body.clone() else {
        panic!("a Started")
    };
    let worktree = started.worktree_path;
    let mut sleep = Command::new("sleep");
    let mut holder = sleep.arg("600").current_dir(&worktree).spawn().unwrap();

    link.send(2, cleanup_of("T-88", &worktree)).await;
    let while_it_lives = link.quiet_for(Duration::from_secs(1)).await;
    holder.kill().unwrap();
    holder.wait().unwrap();
    let answer = link.next().await.unwrap().body;

    assert_eq!(shapes(&while_it_lives), Vec::<String>::new());
    assert_eq!(answer, Some(removed("T-88", &worktree)));
}

/// F5-J163. A cleanup waits for the fetch in its mirror, and a fetch that goes on has no
/// limit on its time.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_that_waits_for_a_fetch_holds_up_none_of_another_repo() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let [other, waits, go] = ["other.git", "waits", "go"].map(|name| host.dir.path().join(name));
    let (from, to) = (host.remote.to_string_lossy(), other.to_string_lossy());
    git(host.dir.path(), &["clone", "-q", "--bare", &from, &to]);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"steps": [init("sess-1"), {"exit": 3}]});
    let assign = |job: &str, id: &str| {
        let mut body = host.assign(job, id, &script);
        if let core_msg::Body::Assign(assign) = &mut body {
            let worktree = assign.worktree.as_mut().unwrap();
            if job == "J-2" {
                worktree.repo = other.display().to_string();
            }
            if job == id {
                worktree.branch = String::new();
                worktree.read_branch = "main".into();
            }
        }
        body
    };
    for (seq, job, id) in [(1, "J-1", "T-1"), (2, "J-2", "T-2"), (3, "J-3", "J-3")] {
        link.send(seq, assign(job, id)).await;
        link.until(is_terminal).await;
    }
    let [of_this, of_other, only_read] = ["T-1", "T-2", "J-3"].map(|id| {
        let place = host.dir.path().join(format!("work/{id}/a1"));
        place.display().to_string()
    });
    let serve = format!(
        "touch {waits}; while [ -e {waits} ] && [ ! -e {go} ]; do sleep 0.05; done; \
         git upload-pack",
        waits = waits.display(),
        go = go.display()
    );
    let cfg = fc_daemon::config::Config::load(&host.config).unwrap();
    let mirror = fc_daemon::git::mirror_path(&cfg, &from);
    git(&mirror, &["config", "remote.origin.uploadpack", &serve]);
    link.send(4, assign("J-4", "T-4")).await;
    assert!(eventually(|| waits.exists()).await, "no fetch begins");

    link.send(5, cleanup_of("T-1", &of_this)).await;
    let meanwhile = link.quiet_for(Duration::from_secs(1)).await;
    link.send(6, cleanup_of("T-2", &of_other)).await;
    link.send(7, cleanup_of("J-3", &only_read)).await;
    let mut others = Vec::new();
    for _ in 0..2 {
        others.push(link.next().await.unwrap().body.unwrap());
    }
    std::fs::write(&go, "").unwrap();
    let last = link.until(|b| matches!(b, Body::CleanupDone(_))).await;

    assert_eq!(shapes(&meanwhile), Vec::<String>::new());
    for answer in [removed("T-2", &of_other), removed("J-3", &only_read)] {
        assert!(others.contains(&answer), "{others:?}");
    }
    assert_eq!(last.last().unwrap().body, Some(removed("T-1", &of_this)));
}

/// F5-J122. The daemon can die between the removal of a worktree and that of
/// the files beside it, or while it deletes the worktree under its other name, and the
/// core asks again.
#[tokio::test(flavor = "multi_thread")]
async fn the_cleanup_of_a_worktree_that_is_gone_removes_the_files_beside_it() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let script = json!({"steps": [init("sess-88"), {"exit": 3}]});
    let mut assign = host.assign("J-88", "T-88", &script);
    let core_msg::Body::Assign(sent) = &mut assign else {
        panic!("an Assign")
    };
    sent.worktree.as_mut().unwrap().files = vec![TextFile {
        name: "task.txt".into(),
        text: "T-1".into(),
    }];
    link.send(1, assign).await;
    let msgs = link.until(is_terminal).await;
    let Some(Body::Started(started)) = msgs[1].body.clone() else {
        panic!("a Started")
    };
    let worktree = started.worktree_path;
    let files = Path::new(&worktree).with_file_name("a1-files");
    let were_there = files.join("task.txt").exists();
    std::fs::remove_dir_all(&worktree).unwrap();

    link.send(2, cleanup_of("T-88", &worktree)).await;
    let answer = link.next().await.unwrap().body;

    assert_eq!(answer, Some(removed("T-88", &worktree)));
    assert_eq!((were_there, files.exists()), (true, false));

    let rest = files.with_file_name("a1.gone");
    std::fs::create_dir(&rest).unwrap();
    std::fs::write(rest.join("README"), "the last file").unwrap();
    link.send(3, cleanup_of("T-88", &worktree)).await;
    let answer = link.next().await.unwrap().body;
    assert_eq!(answer, Some(removed("T-88", &worktree)));
    assert!(!rest.exists());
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

/// The user's `~/.netrc` has a login for the remote. The fetch of a judged
/// head does not send it: the one login is the attempt's token, which git
/// gets from the daemon's credential helper.
#[tokio::test(flavor = "multi_thread")]
async fn the_fetch_of_a_judged_head_logs_in_with_the_attempts_token_only() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let home = host.dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".netrc"),
        "machine 127.0.0.1\nlogin worker\npassword from-netrc\n",
    )
    .unwrap();
    let (url, requests) = web_remote(Some(LOG_IN));
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("HOME", &home)]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    let core_msg::Body::Assign(mut judged) = host.assign("J-1", "J-1", &json!({})) else {
        unreachable!()
    };
    let worktree = judged.worktree.as_mut().unwrap();
    worktree.repo = url;
    worktree.branch = String::new();
    worktree.start_from_sha.clone_from(&host.base_sha);
    worktree.judged_head = true;
    link.send(1, core_msg::Body::Assign(judged)).await;
    link.until(|b| matches!(b, Body::Reject(_))).await;

    let logins: Vec<Option<String>> = requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| {
            let login = request.split_once("Authorization: ")?.1;
            Some(login.lines().next()?.to_owned())
        })
        .collect();
    // x-access-token:ghs-secret-token
    let token = "Basic eC1hY2Nlc3MtdG9rZW46Z2hzLXNlY3JldC10b2tlbg==";
    assert_eq!(logins, [None, Some(token.to_owned())]);
}

/// A directory for the daemon's `PATH` whose `git` is `script`, with the real
/// one as `$GIT`. Returns the whole `PATH`.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
fn git_in_front(host: &Host, script: &str) -> String {
    let bin = host.dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap();
    std::fs::write(
        bin.join("git"),
        format!("#!/bin/sh\nGIT={}\n{script}", real.display()),
    )
    .unwrap();
    std::fs::set_permissions(
        bin.join("git"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    format!("{}:{path}", bin.display())
}

/// Sends the attempt of `J-<seq>` that judges `head`. Returns why the daemon
/// rejected it, or `None` once a placed one has ended.
#[expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]
async fn judge(host: &Host, link: &mut Link, seq: u64, head: &str) -> Option<String> {
    let steps = json!({"steps": [init("sess-1"), result(&json!({"verdict": "pass"}))]});
    let job = format!("J-{seq}");
    let core_msg::Body::Assign(mut judged) = host.assign(&job, &job, &steps) else {
        unreachable!()
    };
    let worktree = judged.worktree.as_mut().unwrap();
    worktree.branch = String::new();
    head.clone_into(&mut worktree.start_from_sha);
    worktree.judged_head = true;
    link.send(seq, core_msg::Body::Assign(judged)).await;
    let msgs = link
        .until(|b| matches!(b, Body::Reject(_)) || is_terminal(b))
        .await;
    let Body::Reject(reject) = msgs.last().unwrap().body.as_ref().unwrap() else {
        return None;
    };
    Some(reject.detail.clone())
}

/// A run pushes with `git push -u`, which writes to the config of the mirror,
/// and git does not wait for that file. Here another one has it at the first
/// try of each write of a placement.
#[tokio::test(flavor = "multi_thread")]
async fn a_placement_goes_on_when_a_run_has_the_config_of_the_mirror() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let d = host.dir.path();
    let (collide, log) = (d.join("collide"), d.join("daemon-1.log"));
    let path = git_in_front(
        &host,
        &format!(
            "at={}\n\
             if [ -e $at ]; then case \" $* \" in *\"$(cat $at)\"*)\n\
             rm $at; : > \"$2/config.lock\"; \"$GIT\" \"$@\"; status=$?\n\
             rm \"$2/config.lock\"; exit $status;; esac; fi\n\
             exec \"$GIT\" \"$@\"\n",
            collide.display()
        ),
    );
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": [init("sess-1"), result(&json!({"outcome": "finish"}))]});

    // The first one is there only in a mirror that is new.
    let writes = [
        " --unset core.bare ",
        " extensions.worktreeConfig true ",
        ".reflogExpire never ",
        ".reflogExpireUnreachable never ",
        ".remote origin ",
        ".merge refs/heads/",
    ];
    for (seq, write) in (1..).zip(writes) {
        std::fs::write(&collide, write).unwrap();
        let (job, task) = (format!("J-{seq}"), format!("T-{seq}"));
        link.send(seq, host.assign(&job, &task, &steps)).await;
        let msgs = link
            .until(|b| matches!(b, Body::Reject(_)) || is_terminal(b))
            .await;

        let end = shapes(&msgs).pop();
        assert_eq!(end, Some(format!("result {job}")), "{write}");
        assert!(!collide.exists(), "{write}");
        let tried_again = std::fs::read_to_string(&log).unwrap();
        let tried_again = tried_again
            .matches("so this is tried again: error: could not lock config file")
            .count();
        assert_eq!(tried_again, usize::try_from(seq).unwrap(), "{write}");
    }
}

/// What another try cannot help ends the placement at once. The daemon's
/// `git` says it here, because who runs the test decides what it may write.
#[tokio::test(flavor = "multi_thread")]
async fn a_placement_that_fails_for_another_reason_is_not_tried_again() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let says = host.dir.path().join("says");
    let path = git_in_front(
        &host,
        &format!(
            "case \" $* \" in *' fetch '*) cat {} >&2; exit 1;; esac\nexec \"$GIT\" \"$@\"\n",
            says.display()
        ),
    );
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": []});

    let of_origin = "refs/remotes/origin/task/T-1";
    for (seq, why) in (1..).zip([
        "error: could not lock config file config: Permission denied".to_owned(),
        "fatal: could not create work tree dir 'a': File exists".to_owned(),
        format!("error: cannot lock ref '{of_origin}': unable to resolve reference"),
        "fatal: tag 'v1': is at another commit".to_owned(),
    ]) {
        std::fs::write(&says, &why).unwrap();
        let job = format!("J-{seq}");
        link.send(seq, host.assign(&job, &job, &steps)).await;
        let msgs = link.until(|b| matches!(b, Body::Reject(_))).await;

        let Some(Body::Reject(reject)) = &msgs.last().unwrap().body else {
            unreachable!()
        };
        assert!(reject.detail.ends_with(&why), "{}", reject.detail);
        let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
        assert!(!log.contains("so this is tried again"), "{log}");
    }
}

/// A git that was killed leaves its lock, and nobody takes it away. The
/// placement gives up, and the log of the daemon says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_placement_whose_mirror_stays_locked_is_rejected_and_logged() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": [init("sess-1"), result(&json!({"outcome": "finish"}))]});
    link.send(1, host.assign("J-1", "T-1", &steps)).await;
    link.until(is_terminal).await;
    let cfg = fc_daemon::config::Config::load(&host.config).unwrap();
    let mirror = fc_daemon::git::mirror_path(&cfg, &host.remote.display().to_string());
    std::fs::write(mirror.join("config.lock"), "").unwrap();

    link.send(2, host.assign("J-2", "T-2", &steps)).await;
    let msgs = link.until(|b| matches!(b, Body::Reject(_))).await;

    let Some(Body::Reject(reject)) = &msgs.last().unwrap().body else {
        unreachable!()
    };
    let why = format!(
        "git config extensions.worktreeConfig true in {}: error: could not lock config file \
         config: File exists",
        mirror.display()
    );
    assert_eq!(reject.detail, why);
    let log = std::fs::read_to_string(host.dir.path().join("daemon-1.log")).unwrap();
    assert_eq!(log.matches("so this is tried again").count(), 4);
    let rejected = format!("attempt 1 of J-2 is rejected, WORKTREE_FAILED: {why}\n");
    assert!(log.contains(&rejected), "{log}");
}

/// Another process of the user touches a file between the checkout and the
/// check of it, and then cuts one short. The first is still the file of the
/// head, whatever its times are. The second is not, however new they are.
#[tokio::test(flavor = "multi_thread")]
async fn a_touched_file_of_a_judged_head_is_taken_and_a_cut_one_is_not() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let d = host.dir.path();
    let (then, seed) = (d.join("then"), d.join("seed"));
    let path = git_in_front(
        &host,
        &format!(
            "\"$GIT\" \"$@\" || exit\n\
             case \" $* \" in *' checkout '*) cd \"$2\" && . {};; esac\n",
            then.display()
        ),
    );
    std::fs::write(seed.join("NEWS"), "news of the change\n").unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "change"]);
    git(&seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&seed, &["rev-parse", "HEAD"]);
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    std::fs::write(&then, "touch -d 2020-01-01 NEWS\n").unwrap();
    let touched = judge(&host, &mut link, 1, &head).await;
    std::fs::write(&then, "truncate -s 5 NEWS\ntouch NEWS\n").unwrap();
    let cut = judge(&host, &mut link, 2, &head).await.unwrap();

    assert_eq!(touched, None);
    assert!(
        cut.starts_with("the checkout does not hold the files of the head: "),
        "{cut}"
    );
}

/// No write that fails gives the reviewer a part of the change. The daemon's
/// `git` here is the real one with a limit on the size of a file, so a write
/// past the limit fails with EFBIG and what came before it stays. It stands
/// in for a full disk, which this test does not make: there the writes fail
/// with ENOSPC, and the smaller files that git writes later fail too.
#[tokio::test(flavor = "multi_thread")]
async fn a_judged_head_whose_files_or_diff_are_cut_short_is_rejected() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let d = host.dir.path();
    let (limit, seed) = (d.join("limit"), d.join("seed"));
    // An ignored SIGXFSZ turns the kill at the limit into a failed write.
    let path = git_in_front(
        &host,
        &format!(
            "trap '' XFSZ\nexec prlimit --fsize=\"$(cat {})\" \"$GIT\" \"$@\"\n",
            limit.display()
        ),
    );
    let news = "one line of the change\n".repeat(20_000);
    std::fs::write(seed.join("NEWS"), &news).unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "change"]);
    git(&seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&seed, &["rev-parse", "HEAD"]);
    let diff = format!("{}\n", git(&seed, &["diff", "HEAD~1", "HEAD"]));
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("PATH", Path::new(&path))]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    let mut ends = Vec::new();
    for (seq, bytes) in [(1, news.len() - 1), (2, diff.len() - 1), (3, diff.len())] {
        std::fs::write(&limit, bytes.to_string()).unwrap();
        ends.push(judge(&host, &mut link, seq, &head).await);
    }

    let [Some(files), Some(cut_diff), None] = &ends[..] else {
        panic!("{ends:#?}");
    };
    assert!(
        files.starts_with("the checkout does not hold the files of the head: "),
        "{files}"
    );
    assert!(
        cut_diff.ends_with("write failure on standard output"),
        "{cut_diff}"
    );
    assert!(!d.join("work/J-1/a1").exists());
    assert!(!d.join("work/J-2/a1").exists());
    assert_eq!(
        std::fs::read_to_string(d.join("work/J-3/a1/base.diff")).unwrap(),
        diff
    );
}

/// The user's git config sends every fetch from the remote elsewhere. It
/// moves a worker's fetch, and not that of a head a run judges.
#[tokio::test(flavor = "multi_thread")]
async fn a_url_the_users_git_config_rewrites_is_not_rewritten_for_a_judged_head() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let d = host.dir.path();
    let (home, seed) = (d.join("home"), d.join("seed"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[url \"{}/elsewhere.git\"]\n\tinsteadOf = {}\n",
            d.display(),
            host.remote.display()
        ),
    )
    .unwrap();
    std::fs::write(seed.join("NEWS"), "x\n").unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "change"]);
    git(&seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&seed, &["rev-parse", "HEAD"]);
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("HOME", &home), ("XDG_CONFIG_HOME", &home)]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": [init("sess-1"), result(&json!({"verdict": "pass"}))]});

    let core_msg::Body::Assign(mut judged) = host.assign("J-1", "J-1", &steps) else {
        unreachable!()
    };
    let worktree = judged.worktree.as_mut().unwrap();
    worktree.branch = String::new();
    worktree.start_from_sha = head;
    worktree.judged_head = true;
    link.send(1, core_msg::Body::Assign(judged)).await;
    let of_the_judged_head = shapes(&link.until(is_terminal).await);
    link.send(2, host.assign("J-2", "T-2", &steps)).await;
    let of_the_worker = link.until(|b| matches!(b, Body::Reject(_))).await;

    assert_eq!(
        of_the_judged_head,
        ["accept J-1", "started J-1", "init sess-1", "result J-1"]
    );
    let Some(Body::Reject(reject)) = &of_the_worker.last().unwrap().body else {
        unreachable!()
    };
    assert!(
        reject
            .detail
            .contains("elsewhere.git' does not appear to be a git repository"),
        "{}",
        reject.detail
    );
}

/// Git can keep refs in another format, and a later version does so unless it
/// is told not to. A git that does not know the format runs this test too.
#[tokio::test(flavor = "multi_thread")]
async fn a_branch_moves_to_the_next_run_also_where_git_has_another_default_for_refs() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let format = Path::new("reftable");
    let _daemon = Daemon(host.spawn_daemon_in(1, &[("GIT_DEFAULT_REF_FORMAT", format)]));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": [init("sess-1"), result(&json!({"outcome": "finish"}))]});

    link.send(1, host.assign("J-1", "T-1", &steps)).await;
    link.until(is_terminal).await;
    let core_msg::Body::Assign(mut fix) = host.assign("J-2", "T-2", &steps) else {
        unreachable!()
    };
    fix.worktree.as_mut().unwrap().branch = "task/T-1".into();
    link.send(2, core_msg::Body::Assign(fix)).await;
    let of_the_fix = link
        .until(|b| matches!(b, Body::Reject(_)) || is_terminal(b))
        .await;

    assert_eq!(
        shapes(&of_the_fix),
        ["accept J-2", "started J-2", "init sess-1", "result J-2"]
    );
}

/// The daemon's user has a git config of their own, the machine has one, and
/// git has a template directory. Here the user's config names an external
/// diff and a filter that the user's attributes file selects for every file,
/// and that file marks every file as binary. The system's config names a
/// file monitor, and the template holds a hook. A worker's worktree runs the
/// filter, the monitor and the hook. The placement of a head for a run that
/// judges it runs none of the four, and its diff has the file's lines.
#[tokio::test(flavor = "multi_thread")]
async fn the_git_config_of_the_user_and_of_the_system_does_not_reach_a_judged_head() {
    use std::os::unix::fs::PermissionsExt;
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let d = host.dir.path();
    let (ran, home, template) = (d.join("ran"), d.join("home"), d.join("template"));
    for dir in [&ran, &home.join(".config/git"), &template.join("hooks")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    // The names of the commands that ran, each of which leaves a file.
    let fired = || {
        let mut names: Vec<String> = std::fs::read_dir(&ran)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let script = |path: std::path::PathBuf, name: &str| {
        std::fs::write(
            &path,
            format!("#!/bin/sh\ntouch {}/{name}\n", ran.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    };
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[filter \"evil\"]\n\tsmudge = \"touch {}/smudge; cat\"\n[diff]\n\texternal = {}\n",
            ran.display(),
            script(d.join("external"), "external"),
        ),
    )
    .unwrap();
    std::fs::write(home.join(".config/git/attributes"), "* filter=evil -diff\n").unwrap();
    let system = d.join("system.gitconfig");
    std::fs::write(
        &system,
        format!(
            "[core]\n\tfsmonitor = {}\n",
            script(d.join("monitor"), "monitor")
        ),
    )
    .unwrap();
    script(template.join("hooks/post-checkout"), "hook");
    let seed = d.join("seed");
    std::fs::write(seed.join("NEWS"), "x\n").unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "change"]);
    git(&seed, &["push", "-q", "origin", "HEAD:change"]);
    let head = git(&seed, &["rev-parse", "HEAD"]);
    let _daemon = Daemon(host.spawn_daemon_in(
        1,
        &[
            ("HOME", &home),
            ("XDG_CONFIG_HOME", &home.join(".config")),
            ("GIT_CONFIG_SYSTEM", &system),
            ("GIT_TEMPLATE_DIR", &template),
        ],
    ));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let steps = json!({"steps": [init("sess-1"), result(&json!({"verdict": "pass"}))]});

    let core_msg::Body::Assign(mut judged) = host.assign("J-1", "J-1", &steps) else {
        unreachable!()
    };
    let worktree = judged.worktree.as_mut().unwrap();
    worktree.branch = String::new();
    worktree.start_from_sha.clone_from(&head);
    worktree.judged_head = true;
    link.send(1, core_msg::Body::Assign(judged)).await;
    let of_the_judged_head = shapes(&link.until(is_terminal).await);
    let for_the_judged_head = fired();
    let core_msg::Body::Assign(mut worker) = host.assign("J-2", "T-2", &steps) else {
        unreachable!()
    };
    worker.worktree.as_mut().unwrap().start_from_sha = head;
    link.send(2, core_msg::Body::Assign(worker)).await;
    link.until(is_terminal).await;

    assert_eq!(
        of_the_judged_head,
        ["accept J-1", "started J-1", "init sess-1", "result J-1"]
    );
    assert_eq!(for_the_judged_head, Vec::<String>::new());
    assert_eq!(
        std::fs::read_to_string(d.join("work/J-1/a1/base.diff")).unwrap(),
        "diff --git a/NEWS b/NEWS\nnew file mode 100644\nindex 0000000..587be6b\n\
         --- /dev/null\n+++ b/NEWS\n@@ -0,0 +1 @@\n+x\n"
    );
    assert_eq!(fired(), ["hook", "monitor", "smudge"]);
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
