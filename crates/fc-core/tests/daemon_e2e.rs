//! One task through the real `factory-daemon` with its scripted runtime
//! (`fc-fake-runtime`) and a local bare repo as the remote: the runtime
//! commits and pushes, the daemon attests the pushed head, and the core
//! opens, arms and lands the PR in the file GitHub, which follows the bare
//! repo's branches.

mod common;

use common::*;
use fc_domain::model::TaskState;
use fc_domain::{RepoName, TaskId};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// The daemon's binaries, built once. They belong to another package, so
/// cargo does not build them for this one's tests.
fn daemon_bins() -> &'static (PathBuf, PathBuf) {
    static BINS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    BINS.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let built = Command::new(cargo)
            .args(["build", "-q", "-p", "fc-daemon", "--bins"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .unwrap();
        assert!(built.success(), "fc-daemon builds");
        // target/<profile>/deps/<this test> -> target/<profile>
        let profile_dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        (
            profile_dir.join("factory-daemon"),
            profile_dir.join("fc-fake-runtime"),
        )
    })
}

fn result_line(head: &str) -> String {
    let envelope = json!({
        "schema": "worker/1",
        "kind": "worker",
        "payload": {
            "outcome": "finish",
            "branch": {"name": "task/T-1", "head_sha": head},
            "pr": {"title": "add a health endpoint", "body_md": "GET /healthz answers 200"}
        },
        "brief_final": {
            "finished": "the endpoint answers 200",
            "done": ["added the route"],
            "verified": [{"claim": "the test passes", "command": "cargo test healthz"}],
            "decisions": [],
            "dead_ends": [],
            "next_step": "none"
        }
    });
    json!({"type": "result", "subtype": "success", "num_turns": 1, "structured_output": envelope,
        "usage": {"input_tokens": 3, "output_tokens": 50, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 20},
        "total_cost_usd": 0.01})
    .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_task_lands_through_the_real_daemon_and_its_scripted_runtime() {
    let (daemon_bin, runtime_bin) = daemon_bins().clone();
    let work = tempfile::tempdir().unwrap();
    let remote = work.path().join("remote.git");
    git(
        work.path(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "master",
            remote.to_str().unwrap(),
        ],
    );
    let seed = work.path().join("seed");
    git(
        work.path(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            seed.to_str().unwrap(),
        ],
    );
    std::fs::write(seed.join("README"), "seed\n").unwrap();
    git(&seed, &["add", "README"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(&seed, &["push", "-q", "origin", "HEAD:master"]);

    let mut h = Harness::with_config(&format!(
        "[remotes]\n\"{REPO}\" = \"{}\"\n",
        remote.display()
    ))
    .await;
    h.fake.follow_git(&RepoName::from(REPO), &remote).unwrap();
    h.start(None).await;
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    let out = h
        .cli(&["host", "add", "work-1", "--tags", "linux"])
        .await
        .unwrap();
    let token = out
        .lines()
        .find_map(|l| l.strip_prefix("token (shown once): "))
        .unwrap();
    std::fs::write(work.path().join("host.token"), token).unwrap();
    let p = |name: &str| work.path().join(name).display().to_string();
    std::fs::write(
        work.path().join("daemon.toml"),
        format!(
            r#"core_url = "https://127.0.0.1:{port}"
ca_cert = "{ca}"
host_id = "work-1"
host_token_file = "{token}"
tags = ["linux"]
state_dir = "{state}"
work_root = "{work_root}"
mirror_root = "{mirrors}"
[resources]
cores = 16
ram_mb = 65536
disk_gb_free = 500
disk_gb_total = 1000
[runtimes.fake]
bin = "{runtime}"
slots = 2
"#,
            port = h.port,
            ca = h.ca().display(),
            token = p("host.token"),
            state = p("state"),
            work_root = p("work"),
            mirrors = p("mirrors"),
            runtime = runtime_bin.display(),
        ),
    )
    .unwrap();
    let daemon_log = std::fs::File::create(work.path().join("daemon.log")).unwrap();
    let mut daemon = tokio::process::Command::new(&daemon_bin)
        .args(["run", "--config", &p("daemon.toml")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(daemon_log)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let daemon_log = || std::fs::read_to_string(work.path().join("daemon.log")).unwrap_or_default();

    // The runtime pushes, then blocks reading its result from a FIFO; the
    // test writes the result once it sees the pushed head, which the runtime
    // cannot know in advance.
    let fifo = work.path().join("result.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let script = json!({"steps": [
        {"emit": {"type": "system", "subtype": "init", "session_id": "s1", "model": "fake-model", "tools": ["Bash"]}},
        {"commit_push": {"file": "health.txt", "content": "ok\n", "message": "add a health endpoint"}},
        {"replay": fifo.display().to_string()}
    ]});
    std::fs::write(work.path().join("script.json"), script.to_string()).unwrap();
    let watcher = {
        let remote = remote.clone();
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let head = Command::new("git")
                    .arg("-C")
                    .arg(&remote)
                    .args(["rev-parse", "--verify", "-q", "refs/heads/task/T-1"])
                    .output()
                    .unwrap();
                if head.status.success() {
                    let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
                    std::fs::write(&fifo, format!("{}\n", result_line(&head))).unwrap();
                    return head;
                }
                assert!(Instant::now() < deadline, "the runtime never pushed");
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };

    let deadline = Instant::now() + Duration::from_secs(60);
    while !h
        .cli(&["status"])
        .await
        .unwrap()
        .contains("host work-1 online")
    {
        assert!(
            Instant::now() < deadline,
            "the daemon never registered:\n{}",
            daemon_log()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&[
        "task",
        "add",
        "--repo",
        REPO,
        "--title",
        "add a health endpoint",
        "--maintenance",
        "--priority",
        "P2",
        "--footprint-files",
        "src/**",
        "--footprint-area",
        "core",
        "--tags",
        "linux",
        "--text-file",
        &p("script.json"),
    ])
    .await
    .unwrap();
    let pushed = watcher.await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !h
        .events()
        .await
        .iter()
        .any(|e| e.body.type_name() == "cleanup.done")
    {
        assert!(
            Instant::now() < deadline,
            "no cleanup.done; core:\n{}\ndaemon:\n{}\nevents: {:?}",
            h.log(),
            daemon_log(),
            types(&h.events().await)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    daemon.kill().await.unwrap();
    h.stop().await;
    let store = h.db.store().await;
    let state = store.rebuild().await.unwrap();
    assert_eq!(
        state.tasks[&TaskId(1)].state,
        TaskState::Done { finished_by: None }
    );
    let world = h.fake.world().unwrap();
    let repo = &world.repos[&RepoName::from(REPO)];
    assert_eq!(repo.prs.len(), 1, "one PR");
    assert_eq!(repo.prs[0].head_sha, pushed, "the PR is the pushed head");
    assert_eq!(repo.merged, [1], "one merge");
    assert!(
        !work.path().join("work/T-1/a1").exists(),
        "the worktree was cleaned up"
    );
    fc_testkit::replay_check_store(&store).await.unwrap();
}
