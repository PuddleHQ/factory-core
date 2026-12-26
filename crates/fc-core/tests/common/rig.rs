//! The harness around the real `factory-daemon`: a core on the file GitHub, a
//! bare repo that it follows, and the scripted runtime.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test support: a panic is how a test fails"
)]

use super::{CI_AND_REVIEW, COMPLEX, HANG, Harness, REPO, died_at, holds, types};
use fc_domain::model::{CleanupOf, TaskState};
use fc_domain::payload::AttemptStarted;
use fc_domain::{AttemptRef, EventBody, RepoName, TaskId};
use fc_store::Store;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        // No detached `git maintenance run --auto` left in a worktree that the
        // daemon's cleanup would see as a live process.
        .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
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

/// The prefixes of the variables cargo sets for one package's build and
/// tests, and not for cargo itself.
pub const PACKAGE_VARS: [&str; 4] = [
    "CARGO_PKG_",
    "CARGO_MANIFEST_",
    "CARGO_BIN_",
    "CARGO_CRATE_",
];

/// The binaries of other packages that a test runs.
#[derive(Clone)]
pub struct Bins {
    pub daemon: PathBuf,
    pub runtime: PathBuf,
    pub cli: PathBuf,
}

/// The binaries, built once. They belong to other packages, so
/// cargo does not build them for this one's tests. The build asked for is
/// the workspace's test build: under `cargo test --workspace` and `cargo
/// nextest run --workspace` it is already done, so nothing is rebuilt and
/// the daemon binary that other tests are running is not replaced. Cargo
/// names the files: where they land depends on its version and its target
/// directory, and cannot be read off this test's own path.
pub fn bins() -> &'static Bins {
    static BINS: OnceLock<Bins> = OnceLock::new();
    BINS.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        // The mutants gate limits the memory of a test's processes (soft
        // RLIMIT_DATA), and the compiler needs more than a test may take.
        let mut nested = Command::new("sh");
        nested
            .args(["-c", r#"ulimit -S -d "$(ulimit -H -d)" && exec "$0" "$@""#])
            .arg(cargo);
        // A test runs with the variables cargo sets for its own package.
        // Build scripts that watch them (ring's does) would take them for a
        // change and rebuild every crate above them.
        for (var, _) in std::env::vars_os() {
            let name = var.to_string_lossy();
            if PACKAGE_VARS.iter().any(|prefix| name.starts_with(prefix)) {
                nested.env_remove(&var);
            }
        }
        // Not `-q`: cargo says what it compiles, or that it waits for the build of
        // another test, and nextest shows that when it ends the test.
        let built = nested
            .args(["test", "--workspace", "--no-run"])
            .arg("--message-format=json")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(built.status.success(), "the workspace builds");
        let messages: Vec<Value> = String::from_utf8_lossy(&built.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let bin = |name: &str| {
            let path: PathBuf = messages
                .iter()
                .filter(|m| {
                    m["reason"] == "compiler-artifact"
                        && m["target"]["name"] == name
                        && m["target"]["kind"] == json!(["bin"])
                        && m["profile"]["test"] == false
                })
                .find_map(|m| m["executable"].as_str())
                .unwrap_or_default()
                .into();
            assert!(
                path.is_file(),
                "cargo's build messages name `{}` as the binary `{name}`, which is not a file",
                path.display()
            );
            path
        };
        Bins {
            daemon: bin("factory-daemon"),
            runtime: bin("fc-fake-runtime"),
            cli: bin("core"),
        }
    })
}

pub fn result_line(head: &str) -> String {
    let payload = json!({
        "outcome": "finish",
        "branch": {"name": "task/T-1", "head_sha": head},
        "pr": {"title": "add a health endpoint", "body_md": "GET /healthz answers 200"}
    });
    result_line_of("worker", &payload)
}

/// The last line of a run of this `kind` whose result has this payload.
pub fn result_line_of(kind: &str, payload: &Value) -> String {
    let envelope = json!({
        "schema": format!("{kind}/1"),
        "kind": kind,
        "payload": payload,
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

/// A new named pipe in `dir`.
pub fn mkfifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(made.success());
    path
}

/// A bare repo with one seed commit on `master`.
pub fn seed_remote(work: &Path) -> PathBuf {
    let remote = work.join("remote.git");
    git(
        work,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "master",
            remote.to_str().unwrap(),
        ],
    );
    let seed = work.join("seed");
    git(
        work,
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
    remote
}

/// The daemon of the files in `work`, armed to die at `kill_at`.
pub fn spawn_daemon(work: &Path, kill_at: Option<&str>) -> tokio::process::Child {
    let mut log = std::fs::OpenOptions::new();
    let log = log.create(true).append(true).open(work.join("daemon.log"));
    tokio::process::Command::new(&bins().daemon)
        .args(["run", "--config"])
        .arg(work.join("daemon.toml"))
        .env(fc_core::kill::ENV, kill_at.unwrap_or_default())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.unwrap())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

/// A core on the file GitHub, a bare repo it follows, and a real daemon
/// enrolled as `work-1`.
pub struct Rig {
    pub h: Harness,
    pub work: tempfile::TempDir,
    pub remote: PathBuf,
    pub daemon: tokio::process::Child,
}

impl Rig {
    /// The core requires `checks`. `core_config` and `runtimes` are appended to
    /// the core's and the daemon's config; `runtimes` may use `{fake}` for the
    /// scripted runtime.
    pub async fn start(checks: &str, core_config: &str, runtimes: &str) -> Self {
        Self::armed(checks, core_config, runtimes, [None, None]).await
    }

    /// The core requires `review` too, and makes its reviews on the scripted
    /// runtime. The core and the daemon are armed to die at `kill_at`.
    pub async fn reviewing(kill_at: [Option<&str>; 2]) -> Self {
        let runtime = "[runtimes.fake]\nbin = \"{fake}\"\nslots = 2\n";
        Self::armed(CI_AND_REVIEW, COMPLEX, runtime, kill_at).await
    }

    /// As `start`, and the core and the daemon are armed to die at `kill_at`.
    pub async fn armed(
        checks: &str,
        core_config: &str,
        runtimes: &str,
        [core_kill_at, daemon_kill_at]: [Option<&str>; 2],
    ) -> Self {
        let runtime_bin = &bins().runtime;
        let work = tempfile::tempdir().unwrap();
        let remote = seed_remote(work.path());
        let config = format!(
            "{core_config}\n[remotes]\n\"{REPO}\" = \"{}\"\n",
            remote.display()
        );
        let mut h = Harness::with_config(checks, &config).await;
        h.fake.follow_git(&RepoName::from(REPO), &remote).unwrap();
        // One limit for all that follows, so that a core or a daemon that stands still
        // shows its log before nextest or the limit of a test ends the test.
        let since = Instant::now();
        let enrolled = tokio::time::timeout(HANG, async {
            h.start(core_kill_at).await;
            h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
                .await
                .unwrap();
            h.cli(&["host", "add", "work-1", "--tags", "linux"])
                .await
                .unwrap()
        })
        .await;
        let out = enrolled.unwrap_or_else(|_| {
            panic!(
                "the core did not enrol a repo and a host; no daemon runs yet; core:\n{}",
                h.log()
            )
        });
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
resource_sample_ms = 200
[resources]
cores = 16
ram_mb = 65536
disk_gb_free = 500
disk_gb_total = 1000
{runtimes}
"#,
                port = h.port,
                ca = h.ca().display(),
                token = p("host.token"),
                state = p("state"),
                work_root = p("work"),
                mirrors = p("mirrors"),
                runtimes = runtimes.replace("{fake}", &runtime_bin.display().to_string()),
            ),
        )
        .unwrap();
        let daemon = spawn_daemon(work.path(), daemon_kill_at);
        let rig = Self {
            h,
            work,
            remote,
            daemon,
        };
        rig.until(
            "the daemon registers",
            HANG.saturating_sub(since.elapsed()),
            async |rig| {
                rig.h
                    .cli(&["status"])
                    .await
                    .unwrap()
                    .contains("host work-1 online")
            },
        )
        .await;
        rig
    }

    pub fn path(&self, name: &str) -> String {
        self.work.path().join(name).display().to_string()
    }

    pub fn daemon_log(&self) -> String {
        std::fs::read_to_string(self.work.path().join("daemon.log")).unwrap_or_default()
    }

    /// Waits for the start of the one review, and returns its directory.
    pub async fn placed_review(&self) -> PathBuf {
        let started = async |rig: &Self| {
            let events = rig.h.events().await;
            events.into_iter().find_map(|e| {
                let EventBody::AttemptStarted(started) = e.body else {
                    return None;
                };
                is_review(&started).then(|| PathBuf::from(started.worktree_path))
            })
        };
        let within = Duration::from_secs(60);
        self.until("attempt.started", within, async |rig| {
            started(rig).await.is_some()
        })
        .await;
        started(self).await.unwrap()
    }

    /// Waits until `n` runs have started that are reviews, or that are not, and
    /// returns the directory of the last one.
    pub async fn started(&self, reviews: bool, n: usize) -> PathBuf {
        let paths = async |rig: &Self| -> Vec<PathBuf> {
            let events = rig.h.events().await;
            let started = events.into_iter().filter_map(|e| {
                let EventBody::AttemptStarted(started) = e.body else {
                    return None;
                };
                (is_review(&started) == reviews).then(|| PathBuf::from(started.worktree_path))
            });
            started.collect()
        };
        let what = format!("start {n} of a run (a review: {reviews})");
        self.until(&what, Duration::from_secs(60), async |rig| {
            paths(rig).await.len() >= n
        })
        .await;
        let paths = paths(self).await;
        assert_eq!(paths.len(), n, "{paths:?}");
        paths[n - 1].clone()
    }

    /// Pushes `script` as the change of T-1, for the review of that head to
    /// play. Returns the head.
    pub fn push_script(&self, script: &Value) -> String {
        let seed = self.work.path().join("seed");
        std::fs::write(seed.join("fake-script.json"), script.to_string()).unwrap();
        git(&seed, &["add", "fake-script.json"]);
        git(&seed, &["commit", "-q", "-m", "a change to review"]);
        git(&seed, &["push", "-q", "origin", "HEAD:refs/heads/task/T-1"]);
        git(&seed, &["rev-parse", "HEAD"])
    }

    /// The daemon armed to die at `point` dies there, and another starts on its
    /// state folder, armed to die at `next`.
    pub async fn daemon_after(&mut self, point: &str, next: Option<&str>) {
        let within = Duration::from_secs(60);
        let died = tokio::time::timeout(within, self.daemon.wait()).await;
        assert!(died.is_ok(), "no death at {point}:\n{}", self.daemon_log());
        assert!(
            self.daemon_log().contains(&died_at(point)),
            "{}",
            self.daemon_log()
        );
        self.daemon = spawn_daemon(self.work.path(), next);
    }

    /// The core armed to die at `point` dies there.
    pub async fn core_dies_at(&mut self, point: &str) {
        self.h.wait_exit().await;
        assert!(self.h.log().contains(&died_at(point)), "{}", self.h.log());
    }

    /// The core armed to die at `point` dies there, and another starts.
    pub async fn take_over_after(&mut self, point: &str) {
        self.core_dies_at(point).await;
        self.h.start(None).await;
    }

    pub async fn until(&self, what: &str, within: Duration, done: impl AsyncFn(&Self) -> bool) {
        assert!(
            holds(within, async || done(self).await).await,
            "{what} did not happen; core:\n{}\ndaemon:\n{}\nevents: {}",
            self.h.log(),
            self.daemon_log(),
            self.events_read().await
        );
    }

    /// The types of the events for the message of a failure, or why there are
    /// none: a Postgres that hangs must not cost the logs.
    async fn events_read(&self) -> String {
        let read = async { Store::connect(&self.h.db.url).await?.load_events().await };
        match tokio::time::timeout(Duration::from_secs(5), read).await {
            Ok(Ok(events)) => format!("{:?}", types(&events)),
            Ok(Err(error)) => format!("the events could not be read: {error}"),
            Err(_) => "the events could not be read: no answer".into(),
        }
    }

    /// Adds the one task, whose text is the file `text_file`.
    pub async fn add_task(&self, title: &str, files: &str, text_file: &str) {
        self.h
            .cli(&[
                "task",
                "add",
                "--repo",
                REPO,
                "--title",
                title,
                "--maintenance",
                "--priority",
                "P2",
                "--footprint-files",
                files,
                "--footprint-area",
                "core",
                "--tags",
                "linux",
                "--text-file",
                &self.path(text_file),
            ])
            .await
            .unwrap();
    }

    /// Adds the one task. Its run makes `commit` and pushes it, takes the
    /// `steps`, and ends with a `finish` that names the pushed head. Returns
    /// that head.
    pub async fn work_and_push(&self, commit: &Value, steps: &[Value]) -> String {
        // The runtime pushes, then blocks reading its result from a FIFO; the
        // test writes the result once it sees the pushed head, which the
        // runtime cannot know in advance.
        let fifo = mkfifo(self.work.path(), "result.fifo");
        let mut script = vec![
            json!({"emit": {"type": "system", "subtype": "init", "session_id": "s1", "model": "fake-model", "tools": ["Bash"]}}),
            json!({"commit_push": commit}),
        ];
        script.extend_from_slice(steps);
        script.push(json!({"replay": fifo.display().to_string()}));
        std::fs::write(
            self.work.path().join("script.json"),
            json!({"steps": script}).to_string(),
        )
        .unwrap();
        let watcher = {
            let remote = self.remote.clone();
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
        self.add_task("add a health endpoint", "src/**", "script.json")
            .await;
        watcher.await.unwrap()
    }

    /// Waits until the log has an event that `wanted` accepts.
    pub async fn until_event(&self, what: &str, wanted: impl Fn(&EventBody) -> bool) {
        self.until(what, Duration::from_secs(60), async |rig| {
            rig.h.events().await.iter().any(|e| wanted(&e.body))
        })
        .await;
    }

    /// Waits for the cleanup, stops both processes, and checks that the
    /// task is done with one PR, merged once, its worktree removed and the
    /// log replayable. Returns the PR's head.
    pub async fn landed(&mut self, within: Duration) -> String {
        let of_task = |body: &EventBody| matches!(body, EventBody::CleanupDone(done) if done.of == CleanupOf::Task(TaskId(1)));
        self.until("the cleanup of the task", within, async |rig| {
            rig.h.events().await.iter().any(|e| of_task(&e.body))
        })
        .await;
        self.daemon.kill().await.unwrap();
        self.h.stop().await;
        let mut store = self.h.db.store().await;
        let state = store.rebuild().await.unwrap();
        assert_eq!(
            state.tasks[&TaskId(1)].state,
            TaskState::Done { finished_by: None }
        );
        let world = self.h.fake.world().unwrap();
        let repo = &world.repos[&RepoName::from(REPO)];
        assert_eq!(repo.prs.len(), 1, "one PR");
        assert_eq!(repo.merged, [1], "one merge");
        assert!(
            !self.work.path().join("work/T-1/a1").exists(),
            "the worktree was cleaned up"
        );
        fc_testkit::assert_replays(&mut store).await;
        repo.prs[0].head_sha.clone()
    }
}

/// A test that fails leaves runs that wait for what it has to say. They end here, and
/// then their folder can go.
impl Drop for Rig {
    fn drop(&mut self) {
        self.daemon.start_kill().ok();
        let work_root = self.work.path().join("work");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let left = processes_of(&work_root);
            if left.is_empty() {
                return;
            }
            Command::new("kill").arg("-9").args(left).output().ok();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The processes of any attempt of this daemon.
pub fn processes_of(work_root: &Path) -> Vec<String> {
    let marker = format!("FC_ATTEMPT={}:", work_root.display());
    processes_with(|var| var.starts_with(marker.as_bytes()))
}

/// The processes of this one attempt.
pub fn processes_of_run(work_root: &Path, at: AttemptRef) -> Vec<String> {
    let (root, AttemptRef { job_id, attempt }) = (work_root.display(), at);
    let marker = format!("FC_ATTEMPT={root}:{job_id}/a{attempt}");
    processes_with(|var| var == marker.as_bytes())
}

/// The processes with a variable that `is_it` accepts.
fn processes_with(is_it: impl Fn(&[u8]) -> bool) -> Vec<String> {
    let is_of_one = |pid: &String| {
        let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        env.split(|b| *b == 0).any(&is_it)
    };
    let all = std::fs::read_dir("/proc").unwrap().flatten();
    let pids = all.map(|entry| entry.file_name().to_string_lossy().into_owned());
    pids.filter(is_of_one).collect()
}

/// Whether the attempt is one of a review: it works on no branch.
pub fn is_review(started: &AttemptStarted) -> bool {
    started.branch.is_empty()
}

/// The directory of a judged `head`, whose one change is its script.
pub fn assert_holds_the_head(dir: &Path, head: &str) {
    assert_eq!(
        git(&dir.join("head"), &["rev-parse", "HEAD"]),
        head,
        "the checkout is the reviewed head"
    );
    let diff = std::fs::read_to_string(dir.join("base.diff")).unwrap();
    assert_eq!(
        diff.lines().find(|line| line.starts_with("+++ ")),
        Some("+++ b/fake-script.json"),
        "the daemon wrote the diff of the head against its base"
    );
}

/// The last line of a run that gives one note on the head it reviews.
pub fn review_result() -> Value {
    review_result_of(&json!({
        "verdict": "notes",
        "findings": [{"file": "README", "what": "one word", "why": "it says little",
            "way_out": "say what the repo is", "blocking": false}],
        "summary": "one note"
    }))
}

/// The last line of a review whose result has this payload.
pub fn review_result_of(payload: &Value) -> Value {
    let envelope = json!({
        "schema": "review/1",
        "kind": "review",
        "payload": payload,
        "brief_final": {"finished": "reviewed the head", "done": [], "verified": [],
            "decisions": [], "dead_ends": [], "next_step": "none"}
    });
    json!({"type": "result", "subtype": "success", "num_turns": 1, "structured_output": envelope,
        "usage": {"input_tokens": 3, "output_tokens": 50, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0},
        "total_cost_usd": 0.01})
}

/// The steps of a run that says it started and then what comes from `fifo`.
pub fn play(fifo: &Path) -> Value {
    json!({"steps": [
        {"emit": {"type": "system", "subtype": "init", "session_id": "s1", "model": "fake-model", "tools": ["Read"]}},
        {"replay": fifo.display().to_string()}
    ]})
}
