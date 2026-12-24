//! The removal of the directory of a judged head (flow 6 §8, F6-J31,
//! F6-J38): what the daemon removes, what it keeps, and what no id, path or
//! link makes it touch.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use common::*;
use fc_daemon::config::Config;
use fc_daemon::git::remove_judged;
use fc_daemon::ledger::AttemptKey;
use fc_proto::hostlink::v1::{
    Cleanup, CleanupDone, Disposition, KeptPath, Kill, TextFile, core_msg, daemon_msg::Body,
    disposition::Action, reject::Reason,
};
use serde_json::{Value, json};

/// A change to judge, on a branch of the remote.
fn push_change(host: &Host) -> String {
    let seed = host.dir.path().join("seed");
    std::fs::write(seed.join("NEWS"), "x\n").unwrap();
    git(&seed, &["add", "NEWS"]);
    git(&seed, &["commit", "-q", "-m", "news"]);
    git(&seed, &["push", "-q", "origin", "HEAD:refs/heads/change"]);
    git(&seed, &["rev-parse", "HEAD"])
}

/// The attempt of `job` that judges `head`, with `steps` as its run.
fn judge(host: &Host, job: &str, attempt: u32, head: &str, steps: &[Value]) -> core_msg::Body {
    let mut body = host.assign(job, job, &json!({"steps": steps}));
    if let core_msg::Body::Assign(judged) = &mut body {
        judged.attempt = attempt;
        judged.token.as_mut().unwrap().attempt = attempt;
        let worktree = judged.worktree.as_mut().unwrap();
        worktree.branch = String::new();
        head.clone_into(&mut worktree.start_from_sha);
        worktree.judged_head = true;
    }
    body
}

fn verdict() -> Vec<Value> {
    vec![init("sess-1"), result(&json!({"verdict": "pass"}))]
}

fn cleanup(id: &str, paths: &[&Path]) -> core_msg::Body {
    core_msg::Body::Cleanup(Cleanup {
        task_id: id.into(),
        paths: paths.iter().map(|p| p.display().to_string()).collect(),
    })
}

async fn done(link: &mut Link) -> CleanupDone {
    let msgs = link.until(|b| matches!(b, Body::CleanupDone(_))).await;
    let Some(Body::CleanupDone(done)) = msgs.last().unwrap().body.clone() else {
        panic!("a CleanupDone")
    };
    done
}

/// The answer that removed `removed` and kept `kept`.
fn answer(id: &str, removed: &[&Path], kept: &[(&Path, &str)]) -> CleanupDone {
    CleanupDone {
        task_id: id.into(),
        removed: removed.iter().map(|p| p.display().to_string()).collect(),
        kept: kept
            .iter()
            .map(|(path, reason)| KeptPath {
                path: path.display().to_string(),
                reason: (*reason).into(),
            })
            .collect(),
    }
}

/// A process with its working directory in `dir`, killed on drop.
struct Holder(Child);

impl Holder {
    fn new(dir: &Path) -> Self {
        let mut sleep = Command::new("sleep");
        Self(sleep.arg("600").current_dir(dir).spawn().unwrap())
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

/// Writes a ledger record of attempt 1 of `job`, as an earlier daemon left it.
fn record(host: &Host, job: &str, id: &str, phase: &Value) {
    let dir = host.dir.path().join("state/attempts");
    std::fs::create_dir_all(&dir).unwrap();
    let record =
        json!({"key": {"job_id": job, "attempt": 1}, "task_id": id, "repo": "", "phase": phase});
    std::fs::write(dir.join(format!("{job}.a1.json")), record.to_string()).unwrap();
}

/// A directory with one file.
fn full(dir: PathBuf) -> PathBuf {
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("file"), "x").unwrap();
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_removes_every_attempt_of_the_job_and_leaves_the_mirror_as_it_is() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let head = push_change(&host);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let work = host.dir.path().join("work");
    let steps = json!({"steps": verdict()});
    link.send(1, host.assign("J-9", "T-9", &steps)).await;
    link.until(is_terminal).await;
    for attempt in [1, 2] {
        let judged = judge(&host, "J-1", attempt, &head, &verdict());
        link.send(u64::from(attempt) + 1, judged).await;
        link.until(is_terminal).await;
    }
    let mirror = std::fs::read_dir(host.dir.path().join("mirrors"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let worktrees = || git(&mirror, &["worktree", "list", "--porcelain"]);
    let before = worktrees();
    // What a worktree would be kept for, and a link out of the directory.
    let (first, second) = (work.join("J-1/a1"), work.join("J-1/a2"));
    std::fs::write(first.join("head/NEWS"), "changed\n").unwrap();
    std::fs::write(first.join("head/scratch"), "new\n").unwrap();
    git(
        &second.join("head"),
        &["commit", "-q", "--allow-empty", "-m", "unpushed"],
    );
    symlink(work.join("T-9"), second.join("head/link")).unwrap();

    link.send(4, cleanup("J-1", &[])).await;
    let removed = done(&mut link).await;
    // The core sends it again on a new stream, and the answer is the same.
    link.send(5, cleanup("J-1", &[])).await;
    let again = done(&mut link).await;

    assert_eq!(removed, answer("J-1", &[&first, &second], &[]));
    assert_eq!(again, removed);
    assert!(!work.join("J-1").exists());
    assert_eq!(worktrees(), before);
    assert!(before.contains("work/T-9/a1"), "{before}");
    assert!(work.join("T-9/a1/README").exists());
}

/// The whole life of a run that reads a branch (flow 5 §3.10): the core learns
/// which commit it read, nothing is attested for it, and its directory goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_reads_a_branch_reports_its_commit_and_leaves_nothing() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let head = push_change(&host);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let mut reads = host.assign("J-1", "J-1", &json!({"steps": verdict()}));
    if let core_msg::Body::Assign(reads) = &mut reads {
        let worktree = reads.worktree.as_mut().unwrap();
        worktree.branch = String::new();
        worktree.read_branch = "change".into();
        worktree.files = vec![TextFile {
            name: "question.txt".into(),
            text: "?".into(),
        }];
    }
    let dir = host.dir.path().join("work/J-1/a1");

    link.send(1, reads).await;
    let msgs = link.until(is_terminal).await;
    let question = std::fs::read_to_string(dir.join("question.txt")).unwrap();
    let servers = host.dir.path().join("state/runs/J-1.a1/mcp.json");
    let servers = std::fs::read_to_string(servers).unwrap();
    std::fs::write(dir.join("head/scratch"), "new\n").unwrap();
    link.send(2, cleanup("J-1", &[])).await;
    let removed = done(&mut link).await;

    let mut started = Vec::new();
    for msg in &msgs {
        if let Some(Body::Started(s)) = &msg.body {
            started.push((
                s.worktree_path.clone(),
                s.branch.clone(),
                s.base_sha.clone(),
            ));
        }
    }
    assert_eq!(started, [(dir.display().to_string(), String::new(), head)]);
    let Some(Body::Result(result)) = &msgs.last().unwrap().body else {
        panic!("no result: {msgs:#?}")
    };
    assert_eq!(result.branch, None);
    assert_eq!(
        (question.as_str(), servers.as_str()),
        ("?", r#"{"mcpServers":{}}"#)
    );
    assert_eq!(removed, answer("J-1", &[&dir], &[]));
    assert!(!host.dir.path().join("work/J-1").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_in_the_checkout_keeps_it_until_a_later_cleanup() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let head = push_change(&host);
    let mut first = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    link.send(1, judge(&host, "J-1", 1, &head, &verdict()))
        .await;
    link.until(is_terminal).await;
    let dir = host.dir.path().join("work/J-1/a1");
    let holder = Holder::new(&dir.join("head"));

    link.send(2, cleanup("J-1", &[])).await;
    let first_answer = done(&mut link).await;
    let whole = dir.join("base.diff").exists() && dir.join("head/NEWS").exists();

    assert_eq!(first_answer, answer("J-1", &[], &[(&dir, "live process")]));
    assert!(whole);

    // The daemon dies with the next cleanup applied and not answered.
    link.send(3, cleanup("J-1", &[])).await;
    link.ack(3).await;
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    drop(link);
    drop(holder);
    std::fs::remove_file(dir.join("base.diff")).unwrap();
    let _second = Daemon(host.spawn_daemon(2));
    let (register, _) = core.register().await;
    assert_eq!(register.last_cmd_seq_applied, 3);
    let mut link = core.reply(register_reply(2)).await;
    link.send(4, cleanup("J-1", &[])).await;

    assert_eq!(
        link.until(|b| matches!(b, Body::CleanupDone(c) if c.kept.is_empty()))
            .await
            .pop()
            .unwrap()
            .body,
        Some(Body::CleanupDone(answer("J-1", &[&dir], &[])))
    );
    assert!(!dir.exists());
}

/// A host that was away learns two things on one stream: that the attempt is
/// to be killed and that the job's directories are to go.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_waits_for_an_attempt_that_still_runs() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let head = push_change(&host);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let hang = [init("sess-1"), json!({"hang": true})];
    link.send(1, judge(&host, "J-1", 1, &head, &hang)).await;
    link.until(|b| matches!(b, Body::RuntimeEvent(_))).await;
    let dir = host.dir.path().join("work/J-1/a1");

    link.send(2, cleanup("J-1", &[])).await;
    let while_it_runs = link.quiet_for(Duration::from_secs(1)).await;
    let was_there = dir.join("head/NEWS").exists();
    link.send(
        3,
        core_msg::Body::Kill(Kill {
            job_id: "J-1".into(),
            attempt: 1,
            reason: "cancelled".into(),
            grace_s: 2,
        }),
    )
    .await;
    let end = link.until(|b| matches!(b, Body::CleanupDone(_))).await;

    assert_eq!((shapes(&while_it_runs), was_there), (vec![], true));
    assert_eq!(shapes(&end[..1]), ["death J-1 Cancelled"]);
    assert_eq!(
        end[1..].iter().map(|m| m.body.clone()).collect::<Vec<_>>(),
        [Some(Body::CleanupDone(answer("J-1", &[&dir], &[])))]
    );
    assert!(!dir.exists());
}

/// The end of a run kills what is left of it, and a killed process holds its
/// working directory until the kernel has ended it.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_waits_for_a_process_that_is_about_to_end() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    record(&host, "J-1", "J-1", &json!({"phase": "ended"}));
    let dir = full(host.dir.path().join("work/J-1/a1"));
    let holder = Holder::new(&dir);
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    link.send(1, cleanup("J-1", &[])).await;
    let while_it_lives = link.quiet_for(Duration::from_secs(1)).await;
    let was_there = dir.join("file").exists();
    drop(holder);
    let removed = done(&mut link).await;

    assert_eq!((shapes(&while_it_lives), was_there), (vec![], true));
    assert_eq!(removed, answer("J-1", &[&dir], &[]));
    assert!(!dir.exists());
}

/// The run made a directory that nobody may write.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_cannot_be_removed_is_kept_with_the_reason() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    record(&host, "J-1", "J-1", &json!({"phase": "ended"}));
    let dir = host.dir.path().join("work/J-1/a1");
    let locked = full(dir.join("locked"));
    // `rm` writes a line for each.
    for n in 0..200 {
        std::fs::write(locked.join(format!("file{n}")), "x").unwrap();
    }
    std::fs::set_permissions(&locked, Permissions::from_mode(0o500)).unwrap();
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    link.send(1, cleanup("J-1", &[])).await;
    let kept = done(&mut link).await;
    std::fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();

    let [only] = kept.kept.as_slice() else {
        panic!("one directory is kept: {kept:?}")
    };
    assert_eq!(
        (only.path.as_str(), kept.removed.len()),
        (dir.to_str().unwrap(), 0)
    );
    assert!(
        only.reason.starts_with("remove failed: rm: cannot remove ")
            && only
                .reason
                .contains(" bytes left out ...\nrm: cannot remove ")
            && only.reason.ends_with(": Permission denied")
            && only.reason.len() < 4200,
        "{}",
        only.reason
    );
    assert!(locked.join("file").exists());
}

/// The processes with `text` in their command line, but for the zombies.
fn processes_that_name(text: &str) -> usize {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|p| std::fs::read(p.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(text))
        .count()
}

/// The remote takes the fetch and never answers, and the daemon is killed
/// there. Its git processes run on, and its ledger names no path.
#[tokio::test(flavor = "multi_thread")]
async fn a_placement_cut_off_by_the_death_of_the_daemon_leaves_no_process_and_no_directory() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let (url, requests) = web_remote(None);
    let mut first = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;
    let mut judged = judge(&host, "J-1", 1, &host.base_sha, &verdict());
    if let core_msg::Body::Assign(assign) = &mut judged {
        assign.worktree.as_mut().unwrap().repo.clone_from(&url);
    }
    link.send(1, judged).await;
    while requests.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The next daemon counts the commands on from the last one recorded.
    link.ack(1).await;
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    drop(link);
    let dir = host.dir.path().join("work/J-1/a1");
    assert!(dir.join("head/.git").exists());
    assert_ne!(processes_that_name(&url), 0);

    let _second = Daemon(host.spawn_daemon(2));
    let (register, _) = core.register().await;
    assert_eq!(register.running.len(), 1);
    let mut reply = register_reply(2);
    reply.dispositions = vec![Disposition {
        job_id: "J-1".into(),
        attempt: 1,
        action: Action::Kill as i32,
    }];
    let mut link = core.reply(reply).await;
    link.send(2, cleanup("J-1", &[])).await;
    let end = link.until(|b| matches!(b, Body::CleanupDone(_))).await;

    assert_eq!(shapes(&end[..1]), ["death J-1 CoreRestart"]);
    assert_eq!(
        end[1..].iter().map(|m| m.body.clone()).collect::<Vec<_>>(),
        [Some(Body::CleanupDone(answer("J-1", &[&dir], &[])))]
    );
    assert!(!dir.exists());
    // The remote still holds every connection, so only a kill ends them.
    while processes_that_name(&url) > 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What the ledger says of an attempt changes nothing: a job that is over
/// has no directory to keep, also one that a reject failed to remove.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_reads_no_path_and_reaches_no_other_directory() {
    let mut core = Core::start().await;
    let host = Host::new(&core);
    let work = host.dir.path().join("work");
    let placed = |id: &str, branch: &str| json!({"worktree": work.join(id).join("a1"), "branch": branch, "base_sha": ""});
    let rejected =
        json!({"phase": "rejected", "reason": Reason::WorktreeFailed as i32, "detail": ""});
    record(&host, "J-1", "J-1", &rejected);
    record(
        &host,
        "J-2",
        "J-2",
        &json!({"phase": "accepted", "placed": placed("J-2", "")}),
    );
    record(
        &host,
        "J-3",
        "T-3",
        &json!({"phase": "ended", "placed": placed("T-3", "task/T-3")}),
    );
    // No core sends these two: a judged attempt that lies in a task's
    // directory, and a job with a branch.
    record(
        &host,
        "J-4",
        "T-4",
        &json!({"phase": "ended", "placed": placed("T-4", "")}),
    );
    record(
        &host,
        "J-5",
        "J-5",
        &json!({"phase": "ended", "placed": placed("J-5", "task/J-5")}),
    );
    let own = full(work.join("J-1/a1"));
    let others = [
        full(work.join("J-1/a10")),
        full(work.join("J-2/a1")),
        full(work.join("T-3/a1")),
        full(work.join("T-4/a1")),
        full(work.join("J-5/a1")),
        full(host.dir.path().join("elsewhere")),
    ];
    let _daemon = Daemon(host.spawn_daemon(1));
    core.register().await;
    let mut link = core.reply(register_reply(1)).await;

    // Ids that name no directory of the work root are refused unanswered.
    for (seq, id) in [
        (1, "../elsewhere"),
        (2, "."),
        (3, ""),
        (4, "J-1/a1"),
        (5, "/"),
    ] {
        link.send(seq, cleanup(id, &[])).await;
    }
    link.ack(5).await;
    // The job of a task, a job that nobody knows, and a job of a prefix.
    for (seq, id) in [(6, "J-3"), (7, "J-77"), (8, "J-")] {
        link.send(seq, cleanup(id, &[])).await;
        assert_eq!(done(&mut link).await, answer(id, &[], &[]));
    }
    for (seq, id) in [(9, "T-3"), (10, "T-4"), (11, "J-5")] {
        link.send(seq, cleanup(id, &[])).await;
        let kept = done(&mut link).await;
        assert_eq!((kept.removed.len(), kept.kept.len()), (0, 1));
        let reason = &kept.kept.first().unwrap().reason;
        assert!(reason.starts_with("unreadable: "), "{reason}");
    }
    // The paths of a command for a job are not read.
    let named: Vec<&Path> = others.iter().map(PathBuf::as_path).collect();
    link.send(12, cleanup("J-1", &named)).await;
    let removed = done(&mut link).await;

    assert_eq!(removed, answer("J-1", &[&own], &[]));
    assert!(!own.exists());
    for other in &others {
        assert!(other.join("file").exists(), "{}", other.display());
    }
}

// ---------- the removal itself ----------

fn key(attempt: u32) -> AttemptKey {
    AttemptKey {
        job_id: "J-1".into(),
        attempt,
    }
}

/// A config with its work root at `<dir>/<work_root>`.
fn config(dir: &Path, work_root: &str) -> Config {
    let path = dir.join("daemon.toml");
    let text = format!(
        "core_url = \"https://localhost:1\"\nca_cert = \"/ca\"\nhost_id = \"h\"\n\
         host_token_file = \"/t\"\nstate_dir = \"{d}/state\"\nwork_root = \"{d}/{work_root}\"\n\
         mirror_root = \"{d}/mirrors\"\n",
        d = dir.display()
    );
    std::fs::write(&path, text).unwrap();
    Config::load(&path).unwrap()
}

#[test]
fn a_removal_takes_one_attempt_and_the_jobs_directory_with_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path(), "work");
    let first = full(dir.path().join("work/J-1/a1"));
    let second = full(dir.path().join("work/J-1/a2"));

    assert_eq!(remove_judged(&cfg, &key(1)).unwrap(), None);
    assert_eq!(
        (first.exists(), second.join("file").exists()),
        (false, true)
    );
    // Gone already, and with the job's directory still there.
    assert_eq!(remove_judged(&cfg, &key(1)).unwrap(), None);
    assert_eq!(remove_judged(&cfg, &key(2)).unwrap(), None);
    assert!(!dir.path().join("work/J-1").exists());
    assert!(dir.path().join("work").exists());
    assert_eq!(remove_judged(&cfg, &key(2)).unwrap(), None);
}

#[test]
fn a_link_in_the_place_of_a_directory_leads_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path(), "work");
    let outside = full(dir.path().join("outside/a1"));
    std::fs::create_dir_all(dir.path().join("work/J-1")).unwrap();
    let link = dir.path().join("work/J-1/a1");

    symlink(&outside, &link).unwrap();
    let of_the_attempt = remove_judged(&cfg, &key(1)).unwrap();
    let link_is_gone = std::fs::symlink_metadata(&link).is_err();
    let of_job = dir.path().join("work/J-1");
    symlink(dir.path().join("outside"), &of_job).unwrap();
    let of_the_job = remove_judged(&cfg, &key(1)).unwrap_err();

    assert_eq!((of_the_attempt, link_is_gone), (None, true));
    assert_eq!(
        of_the_job.to_string(),
        format!("opening {}: ENOTDIR: Not a directory", of_job.display())
    );
    assert!(outside.join("file").exists());
}

/// `/proc` names the real working directory of a process, and the config may
/// name the work root by a link.
#[test]
fn a_process_is_seen_under_a_work_root_that_is_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path(), "link");
    let first = full(dir.path().join("work/J-1/a1"));
    full(dir.path().join("work/J-1/a10"));
    symlink(dir.path().join("work"), dir.path().join("link")).unwrap();

    let holder = Holder::new(&first);
    let held = remove_judged(&cfg, &key(1)).unwrap();
    let of_the_neighbour = remove_judged(&cfg, &key(10)).unwrap();
    let was_there = first.join("file").exists();
    drop(holder);
    let after = remove_judged(&cfg, &key(1)).unwrap();

    assert_eq!((held, was_there), (Some("live process"), true));
    assert_eq!(of_the_neighbour, None);
    assert_eq!((after, first.exists()), (None, false));
}

#[test]
fn a_directory_that_cannot_be_removed_is_an_error_and_a_later_removal_takes_it() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path(), "work");
    let locked = full(dir.path().join("work/J-1/a1/locked"));
    let mode = |mode| std::fs::set_permissions(&locked, Permissions::from_mode(mode)).unwrap();

    mode(0o500);
    let error = remove_judged(&cfg, &key(1)).unwrap_err().to_string();
    mode(0o700);
    let later = remove_judged(&cfg, &key(1)).unwrap();

    assert!(
        error.starts_with("rm: cannot remove ")
            && error.ends_with("/a1/locked/file': Permission denied"),
        "{error}"
    );
    assert_eq!((later, locked.exists()), (None, false));
}
