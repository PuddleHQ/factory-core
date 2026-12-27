//! One attempt driven in-process through `attempt::run` and
//! `attempt::kill_orphan`: what it spools and what it records, with the fake
//! runtime, small `sh` runtimes, and a local bare repo as the remote.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{assistant, git, gone, init, result};
use fc_daemon::attempt::{self, Control, Ctx, Environ, Procs};
use fc_daemon::config::Config;
use fc_daemon::cred::Creds;
use fc_daemon::ledger::{AttemptKey, AttemptRecord, Ledger, Phase, Placed};
use fc_daemon::mcp::Desk;
use fc_daemon::runtime::{Fake, Runtime};
use fc_daemon::spool::{Outbox, Spool};
use fc_daemon::stream::epoch_ts;
use fc_proto::hostlink::v1::{
    Accept, Assign, BranchAttestation, Cause, Death, DirectiveDelivered, Exit, LimitError, Limits,
    Reject, Result as RunResult, ResultResume, RuntimeEvent, RuntimeInfo, SessionInit, Started,
    TextFile, Totals, Turn, Worktree, daemon_msg::Body, reject::Reason, runtime_event::Kind,
};
use nix::fcntl::{FcntlArg, fcntl};
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getpgid};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::mpsc;

const FAKE: &str = env!("CARGO_BIN_EXE_fc-fake-runtime");

/// A runtime that runs `sh -c <script>`, whatever the assignment says.
struct Sh(String, RuntimeInfo);

fn sh(script: &str) -> Arc<dyn Runtime> {
    Arc::new(Sh(
        script.to_owned(),
        RuntimeInfo {
            runtime: "sh".into(),
            available: true,
            ..RuntimeInfo::default()
        },
    ))
}

impl Runtime for Sh {
    fn info(&self) -> &RuntimeInfo {
        &self.1
    }
    fn command(&self, _: &Assign, _: &Path, _: &Path, _: Option<&str>) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", &self.0]);
        c
    }
    /// As for the fake runtime: a coverage build leaves no counters in the
    /// worktree, which cleanup would keep as a dirty tree.
    fn env(&self) -> Vec<(&'static str, OsString)> {
        let name = "LLVM_PROFILE_FILE";
        let path = std::env::var_os(name);
        path.map(|path| (name, path)).into_iter().collect()
    }
}

/// The fake runtime, except that its result resume cannot be spawned.
struct NoResume(Arc<dyn Runtime>);

impl Runtime for NoResume {
    fn info(&self) -> &RuntimeInfo {
        self.0.info()
    }
    fn command(&self, a: &Assign, dir: &Path, wt: &Path, resume: Option<&str>) -> Command {
        match resume {
            None => self.0.command(a, dir, wt, None),
            Some(_) => Command::new("/nonexistent/fc-runtime"),
        }
    }
    fn env(&self) -> Vec<(&'static str, OsString)> {
        self.0.env()
    }
}

/// The first sample of a run comes after an hour.
const NO_SAMPLES: &str = "resource_sample_ms = 3600000";

struct Rig {
    dir: tempfile::TempDir,
    remote: PathBuf,
    base_sha: String,
    ctx: Arc<Ctx>,
}

impl Rig {
    /// The fake runtime as `fake`, plus `extra`.
    fn new(extra: Vec<(&str, Arc<dyn Runtime>)>) -> Self {
        Self::with_procs(extra, Procs::default())
    }

    /// `new` with a daemon that reads the host's processes through `procs`.
    fn with_procs(extra: Vec<(&str, Arc<dyn Runtime>)>, procs: Procs) -> Self {
        Self::with_config(extra, procs, NO_SAMPLES)
    }

    /// `with_procs` with `top` among the config's top-level keys.
    fn with_config(extra: Vec<(&str, Arc<dyn Runtime>)>, procs: Procs, top: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let remote = d.join("remote.git");
        git(
            d,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        let seed = d.join("seed");
        git(
            d,
            &[
                "clone",
                "-q",
                &remote.to_string_lossy(),
                &seed.to_string_lossy(),
            ],
        );
        std::fs::write(seed.join("README"), "seed\n").unwrap();
        git(&seed, &["add", "README"]);
        git(&seed, &["commit", "-q", "-m", "seed"]);
        git(&seed, &["push", "-q", "origin", "HEAD:main"]);
        let base_sha = git(&seed, &["rev-parse", "HEAD"]);
        let config = d.join("daemon.toml");
        std::fs::write(
            &config,
            format!(
                r#"core_url = "https://localhost:1"
ca_cert = "{d}/ca.pem"
host_id = "h-test"
host_token_file = "{d}/host.token"
state_dir = "{d}/state"
work_root = "{d}/work"
mirror_root = "{d}/mirrors"
{top}
[runtimes.fake]
bin = "{FAKE}"
"#,
                d = d.display()
            ),
        )
        .unwrap();
        let cfg = Config::load(&config).unwrap();
        let outbox = Outbox::new(Spool::open(&cfg.state_dir.join("spool"), "boot-t").unwrap());
        let mut runtimes: BTreeMap<String, Arc<dyn Runtime>> = BTreeMap::new();
        runtimes.insert("fake".into(), Arc::new(fake(FAKE)));
        for (name, rt) in extra {
            runtimes.insert(name.into(), rt);
        }
        let ctx = Arc::new(Ctx {
            exe: env!("CARGO_BIN_EXE_factory-daemon").into(),
            outbox: outbox.clone(),
            ledger: Ledger::open(&cfg.state_dir).unwrap(),
            creds: Creds::new(outbox.clone()),
            briefs: Arc::new(Desk::new(outbox, "boot-t")),
            runtimes: runtimes.into(),
            live: std::sync::Mutex::default(),
            ending: std::sync::Mutex::default(),
            procs,
            cfg,
        });
        Self {
            dir,
            remote,
            base_sha,
            ctx,
        }
    }

    fn assign(&self, job: &str, runtime: &str, script: &Value) -> Assign {
        Assign {
            job_id: job.into(),
            attempt: 1,
            runtime: runtime.into(),
            rendered_prompt: script.to_string(),
            worktree: Some(Worktree {
                repo: self.remote.display().to_string(),
                base_branch: "main".into(),
                branch: format!("task/{job}"),
                start_from_sha: String::new(),
                task_id: job.into(),
                judged_head: false,
                last_failure: String::new(),
                previous_verdict: String::new(),
                task_text: String::new(),
                ..Worktree::default()
            }),
            ..Assign::default()
        }
    }

    /// The commit of a branch `change` on the remote, for a run to judge.
    fn change(&self) -> String {
        let seed = self.dir.path().join("seed");
        std::fs::write(seed.join("NEWS"), "x\n").unwrap();
        git(&seed, &["add", "NEWS"]);
        git(&seed, &["commit", "-q", "-m", "change"]);
        git(&seed, &["push", "-q", "origin", "HEAD:change"]);
        git(&seed, &["rev-parse", "HEAD"])
    }

    fn worktree(&self, job: &str) -> PathBuf {
        self.dir.path().join("work").join(job).join("a1")
    }

    fn placed(&self, job: &str) -> Placed {
        Placed {
            worktree: self.worktree(job),
            branch: format!("task/{job}"),
            base_sha: self.base_sha.clone(),
        }
    }

    fn spawn_log(&self) -> PathBuf {
        self.dir.path().join("spawns.log")
    }

    fn spawns(&self) -> Vec<String> {
        std::fs::read_to_string(self.spawn_log())
            .unwrap_or_default()
            .lines()
            .map(|l| l.split(' ').nth(1).unwrap().to_owned())
            .collect()
    }

    /// Runs the attempt to its end with the control channel already closed.
    async fn run(&self, assign: Assign) -> Vec<Body> {
        let (_, rx) = mpsc::unbounded_channel();
        attempt::run(self.ctx.clone(), assign, rx).await;
        self.bodies()
    }

    fn start(
        &self,
        assign: Assign,
    ) -> (tokio::task::JoinHandle<()>, mpsc::UnboundedSender<Control>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (tokio::spawn(attempt::run(self.ctx.clone(), assign, rx)), tx)
    }

    fn bodies(&self) -> Vec<Body> {
        self.ctx
            .outbox
            .spool()
            .after(&|_| 0)
            .into_iter()
            .map(|m| m.body.unwrap())
            .collect()
    }

    /// The spooled bodies once `done` accepts them; within 30 s.
    async fn until(&self, done: impl Fn(&[Body]) -> bool) -> Vec<Body> {
        let deadline = Instant::now() + common::WAIT;
        loop {
            let bodies = self.bodies();
            if done(&bodies) {
                return bodies;
            }
            assert!(Instant::now() < deadline, "stalled after {bodies:#?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn record(&self, job: &str) -> Option<AttemptRecord> {
        self.ctx.ledger.get(&key(job)).unwrap()
    }
}

fn key(job: &str) -> AttemptKey {
    AttemptKey {
        job_id: job.into(),
        attempt: 1,
    }
}

fn accept(job: &str) -> Body {
    Body::Accept(Accept {
        job_id: job.into(),
        attempt: 1,
    })
}

fn event(job: &str, job_seq: u64, kind: Kind) -> Body {
    Body::RuntimeEvent(RuntimeEvent {
        job_id: job.into(),
        attempt: 1,
        job_seq,
        kind: Some(kind),
    })
}

fn init_event(job: &str, job_seq: u64, session: &str) -> Body {
    event(
        job,
        job_seq,
        Kind::Init(SessionInit {
            session_ref: session.into(),
            model: "fake-model".into(),
            tools: vec!["Bash".into()],
        }),
    )
}

fn death(job: &str, cause: Cause, exit: Option<Exit>, errors: &str) -> Body {
    Body::Death(Death {
        job_id: job.into(),
        attempt: 1,
        cause: cause as i32,
        exit,
        schema_errors_json: errors.into(),
        ..Death::default()
    })
}

fn exit_code(code: i32) -> Exit {
    Exit {
        code: Some(code),
        ..Exit::default()
    }
}

fn exit_signal(signal: i32) -> Exit {
    Exit {
        signal: Some(signal),
        ..Exit::default()
    }
}

/// The `Started` the rig's attempt `job` sends, for the pid it reported.
fn started_of(rig: &Rig, job: &str, bodies: &[Body]) -> (i32, Body) {
    let pid = bodies
        .iter()
        .find_map(|b| {
            if let Body::Started(s) = b {
                Some(s.pid)
            } else {
                None
            }
        })
        .expect("a Started");
    let started = Body::Started(Started {
        job_id: job.into(),
        attempt: 1,
        pgid: pid,
        pid,
        worktree_path: rig.worktree(job).display().to_string(),
        branch: format!("task/{job}"),
        base_sha: rig.base_sha.clone(),
    });
    (pid, started)
}

fn has_init(bodies: &[Body]) -> bool {
    bodies
        .iter()
        .any(|b| matches!(b, Body::RuntimeEvent(e) if matches!(e.kind, Some(Kind::Init(_)))))
}

/// A stream-json line, quoted for `sh`.
fn sh_line(v: &Value) -> String {
    format!("'{v}'")
}

fn init_line() -> String {
    sh_line(init("sess-1").get("emit").unwrap())
}

#[tokio::test]
async fn a_runtime_that_is_not_there_is_rejected_and_recorded() {
    let rig = Rig::new(vec![(
        "gone",
        Arc::new(fake("/nonexistent/fc-fake-runtime")),
    )]);
    let gone = rig.assign("A1-1", "gone", &json!({}));
    let unknown = rig.assign("A1-2", "claude-cli", &json!({}));
    rig.run(gone).await;
    let bodies = rig.run(unknown).await;
    let reject = |job: &str, rt: &str| {
        Body::Reject(Reject {
            job_id: job.into(),
            attempt: 1,
            reason: Reason::RuntimeUnavailable as i32,
            detail: format!("runtime `{rt}` is not available"),
        })
    };
    assert_eq!(
        bodies,
        [reject("A1-1", "gone"), reject("A1-2", "claude-cli")]
    );
    assert_eq!(
        rig.record("A1-2").unwrap().phase,
        Phase::Rejected {
            reason: Reason::RuntimeUnavailable as i32,
            detail: "runtime `claude-cli` is not available".into(),
        }
    );
    assert!(rig.ctx.live.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_repo_that_cannot_be_cloned_is_rejected_as_a_worktree_failure() {
    let rig = Rig::new(vec![]);
    let mut a = rig.assign("A2-1", "fake", &json!({}));
    let repo = rig.dir.path().join("no-such-repo");
    a.worktree.as_mut().unwrap().repo = repo.display().to_string();
    let bodies = rig.run(a).await;
    let mirror = rig.dir.path().join(format!(
        "mirrors/{}.git",
        repo.display()
            .to_string()
            .trim_start_matches('/')
            .replace(['/', '_'], "_")
    ));
    let detail = format!(
        "git -c credential.helper= -c credential.helper={helper} clone --bare {repo} {mirror} in {root}: \
         fatal: repository '{repo}' does not exist",
        helper =
            fc_daemon::git::helper_command(&rig.ctx.exe, &rig.ctx.cfg.cred_socket(), &key("A2-1")),
        repo = repo.display(),
        mirror = mirror.with_extension("half").display(),
        root = rig.dir.path().join("mirrors").display(),
    );
    assert_eq!(
        bodies,
        [Body::Reject(Reject {
            job_id: "A2-1".into(),
            attempt: 1,
            reason: Reason::WorktreeFailed as i32,
            detail,
        })]
    );
}

#[tokio::test]
async fn a_judged_head_that_changes_nothing_is_rejected_as_a_worktree_failure() {
    let rig = Rig::new(vec![]);
    let mut assign = rig.assign("J-6", "fake", &json!({}));
    let worktree = assign.worktree.as_mut().unwrap();
    worktree.branch = String::new();
    worktree.start_from_sha.clone_from(&rig.base_sha);
    worktree.judged_head = true;

    let bodies = rig.run(assign).await;

    assert_eq!(
        bodies,
        [Body::Reject(Reject {
            job_id: "J-6".into(),
            attempt: 1,
            reason: Reason::WorktreeFailed as i32,
            detail: "the head changes nothing against main".into(),
        })]
    );
    assert!(!rig.worktree("J-6").exists());
}

/// A kill does not wait for the end of the earlier attempt, which this one
/// waits 40 s for (F6-J151), nor for the placement after it.
#[tokio::test]
async fn a_kill_ends_an_attempt_that_waits_for_an_earlier_one_before_it_is_placed() {
    let rig = Rig::new(vec![]);
    let earlier = AttemptRecord {
        key: key("A7-1"),
        task_id: "A7-1".into(),
        repo: String::new(),
        phase: Phase::Assigned,
    };
    rig.ctx.ledger.put(&earlier).unwrap();
    let mut assign = rig.assign("A7-1", "fake", &json!({}));
    assign.attempt = 2;
    let (run, control) = rig.start(assign);
    control.send(Control::Directive("a word".into())).unwrap();
    let cause = Cause::Cancelled;
    let grace = Duration::from_secs(30);
    control.send(Control::Kill { cause, grace }).unwrap();

    let ended = tokio::time::timeout(Duration::from_secs(20), run).await;

    ended.expect("the kill ends the wait").unwrap();
    assert_eq!(
        rig.bodies(),
        [Body::Death(Death {
            job_id: "A7-1".into(),
            attempt: 2,
            cause: cause as i32,
            ..Death::default()
        })]
    );
    assert!(!rig.dir.path().join("work/A7-1").exists());
}

/// It comes while the attempt waits for an earlier one, or is placed.
#[tokio::test]
async fn a_directive_that_comes_before_the_runtime_is_there_goes_to_the_run() {
    for waits in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("directive");
        let script = format!(
            "read -r prompt; echo {init}; read -r d; printf '%s\\n' \"$d\" > {got}; echo {result}",
            init = init_line(),
            result = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
            got = got.display(),
        );
        let rig = Rig::new(vec![("sh", sh(&script))]);
        let mut earlier = AttemptRecord {
            key: key("A7-2"),
            task_id: "A7-2".into(),
            repo: String::new(),
            phase: Phase::Assigned,
        };
        if waits {
            rig.ctx.ledger.put(&earlier).unwrap();
        }
        let mut assign = rig.assign("A7-2", "sh", &json!({}));
        assign.attempt = 2;
        let (run, control) = rig.start(assign);
        control
            .send(Control::Directive("look at the tests".into()))
            .unwrap();
        // The run gets to its wait, or into its placement.
        tokio::task::yield_now().await;
        earlier.phase = Phase::Ended { placed: None };
        rig.ctx.ledger.put(&earlier).unwrap();

        tokio::time::timeout(common::WAIT, run)
            .await
            .expect("the runtime gets the directive")
            .unwrap();

        assert!(matches!(rig.bodies().last(), Some(Body::Result(_))));
        assert_eq!(
            std::fs::read_to_string(&got).unwrap(),
            attempt::user_line("look at the tests"),
            "waits: {waits}"
        );
    }
}

/// An assignment of `job`, a row of its own, on the branch of `owner`.
fn on_the_branch_of(rig: &Rig, owner: &str, job: &str, script: &Value) -> Assign {
    let mut assign = rig.assign(job, "fake", script);
    assign.worktree.as_mut().unwrap().branch = format!("task/{owner}");
    assign
}

fn started(bodies: &[Body]) -> Vec<String> {
    let mut jobs = Vec::new();
    for body in bodies {
        if let Body::Started(started) = body {
            jobs.push(started.job_id.clone());
        }
    }
    jobs
}

fn in_use(rig: &Rig, owner: &str, job: &str) -> Body {
    Body::Reject(Reject {
        job_id: job.into(),
        attempt: 1,
        reason: Reason::WorktreeFailed as i32,
        detail: format!(
            "the worktree {} is in use: attempt 1 of {owner} still runs there",
            rig.worktree(owner).display()
        ),
    })
}

/// A fix row and the owner of its branch on one host (J79).
#[tokio::test]
async fn a_run_on_the_branch_of_another_is_rejected_until_that_one_has_ended() {
    let rig = Rig::new(vec![]);
    let hangs = json!({"steps": [init("sess-1"), {"hang": true}]});
    let (owner, kill) = rig.start(rig.assign("A5-1", "fake", &hangs));
    rig.until(|bodies| !started(bodies).is_empty()).await;
    let fix = |job| on_the_branch_of(&rig, "A5-1", job, &json!({"steps": [init("sess-2")]}));

    let beside = rig.run(fix("A5-2")).await;
    let owner_is_on = git(&rig.worktree("A5-1"), &["branch", "--show-current"]);
    kill.send(Control::Kill {
        cause: Cause::Cancelled,
        grace: Duration::ZERO,
    })
    .unwrap();
    owner.await.unwrap();
    let after = rig.run(fix("A5-3")).await;

    assert_eq!(beside.last(), Some(&in_use(&rig, "A5-1", "A5-2")));
    assert_eq!(owner_is_on, "task/A5-1");
    assert_eq!(started(&after), ["A5-1", "A5-3"]);
    assert_eq!(
        ["A5-1", "A5-3"].map(|job| git(&rig.worktree(job), &["branch", "--show-current"])),
        ["", "task/A5-1"]
    );
}

/// Nothing cleans up the owner's worktree while its pull request is open, so a
/// repair on the same host finds it there, on the branch (F5-J110, F5-J122).
#[tokio::test]
async fn a_repair_takes_the_branch_from_the_owners_ended_worktree_with_its_files_beside_it() {
    let script = format!(
        "cat ../a1-files/task.txt >> README; \
         git -c user.name=t -c user.email=t@example.invalid commit -qam change --allow-empty; \
         git push -q; echo {init}; echo {done}; cat >/dev/null",
        init = init_line(),
        done = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let branch = |job| git(&rig.worktree(job), &["branch", "--show-current"]);
    let head = |job| git(&rig.worktree(job), &["rev-parse", "HEAD"]);
    rig.run(rig.assign("A9-1", "sh", &json!({}))).await;
    let owners_head = head("A9-1");
    assert_eq!(branch("A9-1"), "task/A9-1");
    let mut assign = on_the_branch_of(&rig, "A9-1", "A9-2", &json!({}));
    assign.runtime = "sh".into();
    let worktree = assign.worktree.as_mut().unwrap();
    worktree.files = vec![text_file("task.txt", "the owner's task\n")];
    let repo = worktree.repo.clone();

    let bodies = rig.run(assign).await;

    assert_eq!(["A9-1", "A9-2"].map(branch), ["", "task/A9-1"]);
    assert_eq!(head("A9-1"), owners_head);
    let repair = rig.worktree("A9-2");
    let log = git(&repair, &["log", "--format=%H", "-2"]);
    let repaired = head("A9-2");
    assert_eq!(log, format!("{repaired}\n{owners_head}"));
    assert_eq!(
        git(&repair, &["show", "HEAD:README"]),
        "seed\nthe owner's task"
    );
    let Some(Body::Result(result)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    let read = result.branch.as_ref().unwrap();
    assert_eq!(
        (&*read.branch, &*read.remote_head_sha),
        ("task/A9-1", &*repaired)
    );
    let files = repair.with_file_name("a1-files");
    assert!(files.join("task.txt").exists());
    fc_daemon::git::remove(&rig.ctx.cfg, &repo, &repair, "task/A9-1", || Ok(Vec::new()))
        .await
        .unwrap();
    assert!(!repair.exists() && !files.exists());
    assert!(rig.worktree("A9-1").exists());
}

/// Such an attempt has no runtime yet, and is about to start one.
#[tokio::test]
async fn an_attempt_has_its_worktree_from_its_assignment_on() {
    let rig = Rig::new(vec![]);
    let script = json!({"steps": [init("sess-1")]});
    rig.run(rig.assign("A8-1", "fake", &script)).await;
    let placed = rig.placed("A8-1");
    let phases = [
        ("A8-2", Phase::Assigned),
        ("A8-3", Phase::Accepted { placed }),
    ];

    for (job, phase) in phases {
        let mut owner = rig.record("A8-1").unwrap();
        owner.phase = phase;
        rig.ctx.ledger.put(&owner).unwrap();
        let bodies = rig.run(on_the_branch_of(&rig, "A8-1", job, &script)).await;
        assert_eq!(bodies.last(), Some(&in_use(&rig, "A8-1", job)));
    }

    let on = git(&rig.worktree("A8-1"), &["branch", "--show-current"]);
    assert_eq!(on, "task/A8-1");
}

#[tokio::test]
async fn of_two_runs_on_one_branch_that_start_at_once_one_is_rejected() {
    let rig = Rig::new(vec![]);
    let hangs = json!({"steps": [init("sess-1"), {"hang": true}]});
    let jobs = ["A6-1", "A6-2"];
    for job in jobs {
        let key = key(job);
        let task_id = job.into();
        let (repo, phase) = (String::new(), Phase::Assigned);
        // `Link::assign` records both before either is placed.
        rig.ctx
            .ledger
            .put(&AttemptRecord {
                key,
                task_id,
                repo,
                phase,
            })
            .unwrap();
    }
    let runs = jobs.map(|job| rig.start(on_the_branch_of(&rig, "A6-0", job, &hangs)));

    let bodies = rig
        .until(|bodies| {
            !started(bodies).is_empty() && bodies.iter().any(|b| matches!(b, Body::Reject(_)))
        })
        .await;
    for (_, kill) in &runs {
        let cause = Cause::Cancelled;
        kill.send(Control::Kill {
            cause,
            grace: Duration::ZERO,
        })
        .ok();
    }
    for (run, _) in runs {
        run.await.unwrap();
    }

    let [first] = &started(&bodies)[..] else {
        panic!("one run: {bodies:#?}")
    };
    let second = jobs.into_iter().find(|job| job != first).unwrap();
    assert!(bodies.contains(&in_use(&rig, first, second)), "{bodies:#?}");
}

#[tokio::test]
async fn a_kill_that_comes_before_the_spawn_ends_the_attempt_without_a_runtime() {
    let rig = Rig::new(vec![]);
    let script = json!({"spawn_log": rig.spawn_log(), "steps": [init("sess-1")]});
    let (tx, rx) = mpsc::unbounded_channel();
    tx.send(Control::Directive("a word".into())).unwrap();
    tx.send(Control::Kill {
        cause: Cause::Cancelled,
        grace: Duration::ZERO,
    })
    .unwrap();
    attempt::run(rig.ctx.clone(), rig.assign("A3-1", "fake", &script), rx).await;
    assert_eq!(
        rig.bodies(),
        [accept("A3-1"), death("A3-1", Cause::Cancelled, None, "")]
    );
    assert_eq!(rig.spawns(), Vec::<String>::new());
    assert_eq!(
        rig.record("A3-1").unwrap().phase,
        Phase::Ended {
            placed: Some(rig.placed("A3-1"))
        }
    );
}

#[tokio::test]
async fn an_attempt_dir_that_cannot_be_made_is_an_unknown_death() {
    let rig = Rig::new(vec![]);
    std::fs::create_dir_all(rig.dir.path().join("state")).unwrap();
    std::fs::write(rig.dir.path().join("state/runs"), "not a dir").unwrap();
    let bodies = rig.run(rig.assign("A4-1", "fake", &json!({}))).await;
    assert_eq!(
        bodies,
        [
            accept("A4-1"),
            death(
                "A4-1",
                Cause::Unknown,
                None,
                r#"["attempt dir: Not a directory (os error 20)"]"#
            )
        ]
    );
}

#[tokio::test]
async fn a_runtime_that_cannot_be_spawned_is_an_unknown_death() {
    let rig = Rig::new(vec![]);
    std::fs::create_dir_all(rig.dir.path().join("state/runs/A5-1.a1/stderr.log")).unwrap();
    let bodies = rig.run(rig.assign("A5-1", "fake", &json!({}))).await;
    assert_eq!(
        bodies,
        [
            accept("A5-1"),
            death(
                "A5-1",
                Cause::Unknown,
                None,
                r#"["spawn: Is a directory (os error 21)"]"#
            )
        ]
    );
}

#[tokio::test]
async fn a_run_that_exits_without_a_result_dies_with_its_exit() {
    let rig = Rig::new(vec![]);
    let script = json!({"steps": [init("sess-1"), {"exit": 3}]});
    let bodies = rig.run(rig.assign("A6-1", "fake", &script)).await;
    let (pid, started) = started_of(&rig, "A6-1", &bodies);
    assert_eq!(
        bodies,
        [
            accept("A6-1"),
            started,
            init_event("A6-1", 0, "sess-1"),
            death("A6-1", Cause::Unknown, Some(exit_code(3)), ""),
        ]
    );
    let Some(AttemptRecord {
        phase: Phase::Ended { placed },
        ..
    }) = rig.record("A6-1")
    else {
        panic!("not ended: {:?}", rig.record("A6-1"));
    };
    assert_eq!(placed, Some(rig.placed("A6-1")));
    assert!(!common::alive(pid));
}

#[tokio::test]
async fn a_usage_limit_death_carries_the_reset_and_any_other_death_does_not() {
    let rig = Rig::new(vec![]);
    let limit = json!({"emit": {"type": "system", "subtype": "api_retry",
        "usage_limit": {"rate_limit_type": "five_hour", "resets_at": 1_797_790_800u64}}});
    let limit_event = |job: &str| {
        event(
            job,
            1,
            Kind::LimitError(LimitError {
                window: "five_hour".into(),
                reset_at: Some(epoch_ts(1_797_790_800)),
            }),
        )
    };

    let used_up = json!({"steps": [init("sess-1"), limit, {"exit": 1}]});
    let bodies = rig.run(rig.assign("A7-1", "fake", &used_up)).await;
    let (_, started) = started_of(&rig, "A7-1", &bodies);
    assert_eq!(
        bodies,
        [
            accept("A7-1"),
            started,
            init_event("A7-1", 0, "sess-1"),
            limit_event("A7-1"),
            Body::Death(Death {
                job_id: "A7-1".into(),
                attempt: 1,
                cause: Cause::Usage as i32,
                exit: Some(exit_code(1)),
                limit_reset_at: Some(epoch_ts(1_797_790_800)),
                ..Death::default()
            }),
        ]
    );

    let hung = json!({"steps": [init("sess-2"), limit, {"hang": true}]});
    let (run, tx) = rig.start(rig.assign("A7-2", "fake", &hung));
    rig.until(|b| {
        b.iter()
            .filter(|b| matches!(b, Body::RuntimeEvent(_)))
            .count()
            == 4
    })
    .await;
    tx.send(Control::Kill {
        cause: Cause::Cancelled,
        grace: common::LONG_GRACE,
    })
    .unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("a kill ends the run")
        .unwrap();
    assert_eq!(
        rig.bodies().last().unwrap(),
        &death("A7-2", Cause::Cancelled, Some(exit_signal(15)), "")
    );
}

fn result_with(structured: &Value, turns: u32, tokens: [u64; 4], cost: f64) -> Value {
    json!({"emit": {"type": "result", "subtype": "success", "num_turns": turns,
        "structured_output": structured,
        "usage": {"input_tokens": tokens[0], "output_tokens": tokens[1],
                  "cache_read_input_tokens": tokens[2], "cache_creation_input_tokens": tokens[3]},
        "total_cost_usd": cost}})
}

#[tokio::test]
async fn a_resumed_run_adds_both_runs_totals_to_its_result() {
    let rig = Rig::new(vec![]);
    let script = json!({"spawn_log": rig.spawn_log(),
        "steps": [init("sess-1"), assistant("msg-1", "Bash", "tu-1"),
                  result_with(&Value::Null, 1, [3, 50, 100, 20], 0.25)],
        "resume_steps": [init("sess-1"), result_with(&json!({"outcome": "finish"}), 2, [5, 7, 11, 13], 0.5)]});
    let bodies = rig.run(rig.assign("A8-1", "fake", &script)).await;
    let (_, started) = started_of(&rig, "A8-1", &bodies);
    let Some(Body::Result(mut r)) = bodies.last().cloned() else {
        panic!("no result: {bodies:#?}");
    };
    assert!(r.branch.as_mut().unwrap().read_at.take().is_some());
    assert_eq!(
        bodies[..bodies.len() - 1],
        [
            accept("A8-1"),
            started,
            init_event("A8-1", 0, "sess-1"),
            event(
                "A8-1",
                1,
                Kind::Turn(Turn {
                    turn_no: 1,
                    input_tokens: 3,
                    output_tokens: 7,
                    cache_read_tokens: 100,
                    cache_write_tokens: 20,
                    context_tokens: 123,
                })
            ),
            event(
                "A8-1",
                1,
                Kind::ToolUse(fc_proto::hostlink::v1::ToolUse {
                    tool: "Bash".into(),
                    tool_use_id: "tu-1".into(),
                })
            ),
            event(
                "A8-1",
                3,
                Kind::ResultResume(ResultResume {
                    errors: vec!["the run ended `success` without structured_output".into()],
                    context_tokens: 123,
                })
            ),
            init_event("A8-1", 3, "sess-1"),
        ]
    );
    assert_eq!(
        r,
        RunResult {
            job_id: "A8-1".into(),
            attempt: 1,
            payload_json: br#"{"outcome":"finish"}"#.to_vec(),
            exit: Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            }),
            totals: Some(Totals {
                turns: 3,
                input_tokens: 8,
                output_tokens: 57,
                cache_read_tokens: 111,
                cache_write_tokens: 33,
                cost_usd_estimate: 0.75,
            }),
            branch: Some(BranchAttestation {
                repo: rig.remote.display().to_string(),
                branch: "task/A8-1".into(),
                remote_head_sha: String::new(),
                read_at: None,
                absent: true,
            }),
            result_resumed: true,
            raw_tail_ref: String::new(),
        }
    );
    assert_eq!(rig.spawns(), ["steps", "resume_steps"]);
}

/// §7.4: the resume's three-turn cap is its own, not the job's turn
/// ceiling. A resume that runs into it still has no valid result, for the
/// reasons the first run ended with.
#[tokio::test]
async fn a_resume_that_hits_its_turn_cap_dies_invalid_with_the_first_runs_errors() {
    let rig = Rig::new(vec![]);
    let out_of_turns = json!({"emit": {"type": "result", "subtype": "error_max_turns",
        "num_turns": 3, "errors": ["Reached maximum number of turns (3)"]}});
    let script = json!({"spawn_log": rig.spawn_log(),
        "steps": [init("sess-1"), result(&Value::Null)],
        "resume_steps": [init("sess-1"), out_of_turns]});

    let bodies = rig.run(rig.assign("A12-1", "fake", &script)).await;

    let Some(Body::Death(died)) = bodies.last() else {
        panic!("no death: {bodies:#?}");
    };
    assert_eq!(
        (died.cause(), died.schema_errors_json.as_str()),
        (
            Cause::InvalidResult,
            r#"["the run ended `success` without structured_output"]"#
        )
    );
    assert_eq!(rig.spawns(), ["steps", "resume_steps"]);
}

#[tokio::test]
async fn a_run_past_the_resume_token_limit_dies_invalid_without_a_resume() {
    let rig = Rig::new(vec![]);
    let script = json!({"spawn_log": rig.spawn_log(),
        "steps": [init("sess-1"), assistant("msg-1", "Bash", "tu-1"), result(&Value::Null)]});
    let mut a = rig.assign("A9-1", "fake", &script);
    a.limits = Some(Limits {
        result_resume_max_tokens: 123,
        ..Limits::default()
    });
    let bodies = rig.run(a).await;
    assert_eq!(
        bodies.last().unwrap(),
        &death(
            "A9-1",
            Cause::InvalidResult,
            Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            }),
            r#"["the run ended `success` without structured_output"]"#
        )
    );
    assert_eq!(rig.spawns(), ["steps"]);
}

#[tokio::test]
async fn a_resume_that_cannot_be_spawned_dies_invalid_with_the_first_runs_exit() {
    let no_resume = NoResume(Arc::new(fake(FAKE)));
    let rig = Rig::new(vec![("no-resume", Arc::new(no_resume))]);
    let script = json!({"steps": [init("sess-1"), result(&Value::Null)]});
    let bodies = rig.run(rig.assign("A11-1", "no-resume", &script)).await;
    assert_eq!(
        bodies.last().unwrap(),
        &death(
            "A11-1",
            Cause::InvalidResult,
            Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            }),
            r#"["resume spawn: No such file or directory (os error 2)"]"#
        )
    );
}

fn fake(bin: &str) -> Fake {
    Fake::new(&fc_daemon::config::RuntimeConfig {
        enabled: true,
        bin: Some(bin.into()),
        slots: 1,
    })
    .unwrap()
}

/// Waits until `path` exists; within 30 s.
async fn appears(path: &Path) {
    let deadline = Instant::now() + common::WAIT;
    while !path.exists() {
        assert!(Instant::now() < deadline, "no {}", path.display());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Runs `script` as runtime `sh` until it has printed its init line, then
/// kills it with `kills`, and returns the attempt's death.
async fn kill_sh(job: &str, script: &str, kills: &[(Cause, Duration)]) -> (Body, Duration) {
    kill_sh_once(job, script, None, kills).await
}

/// As `kill_sh`. With `ready`, the kills wait until the script has also
/// made that file in its worktree.
async fn kill_sh_once(
    job: &str,
    script: &str,
    ready: Option<&str>,
    kills: &[(Cause, Duration)],
) -> (Body, Duration) {
    let rig = Rig::new(vec![("sh", sh(script))]);
    kill_run(&rig, job, ready, kills).await
}

/// As `kill_sh_once`, for the `sh` runtime of `rig`.
async fn kill_run(
    rig: &Rig,
    job: &str,
    ready: Option<&str>,
    kills: &[(Cause, Duration)],
) -> (Body, Duration) {
    let (run, tx) = rig.start(rig.assign(job, "sh", &json!({})));
    rig.until(has_init).await;
    if let Some(file) = ready {
        appears(&rig.worktree(job).join(file)).await;
    }
    let at = Instant::now();
    for &(cause, grace) in kills {
        tx.send(Control::Kill { cause, grace }).unwrap();
    }
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("a kill ends the run")
        .unwrap();
    let took = at.elapsed();
    (rig.bodies().last().unwrap().clone(), took)
}

#[tokio::test]
async fn a_runtime_that_ends_on_sigterm_within_the_grace_is_not_sigkilled() {
    let script = format!(
        "trap 'exit 0' TERM; echo {}; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, _) = kill_sh("K12", &script, &[(Cause::Cancelled, common::LONG_GRACE)]).await;
    assert_eq!(end, death("K12", Cause::Cancelled, Some(exit_code(0)), ""));
}

#[tokio::test]
async fn a_runtime_that_ignores_sigterm_is_sigkilled_after_the_grace() {
    let script = format!(
        "trap '' TERM; echo {}; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, took) = kill_sh(
        "K13",
        &script,
        &[(Cause::Cancelled, Duration::from_millis(300))],
    )
    .await;
    assert_eq!(
        end,
        death("K13", Cause::Cancelled, Some(exit_signal(9)), "")
    );
    assert!(took >= Duration::from_millis(300), "took {took:?}");
}

#[tokio::test]
async fn a_second_kill_changes_neither_the_cause_nor_the_grace() {
    let script = format!(
        "trap '' TERM; echo {}; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, took) = kill_sh(
        "K14",
        &script,
        &[
            (Cause::Cancelled, Duration::from_millis(500)),
            (Cause::BudgetExceeded, Duration::ZERO),
        ],
    )
    .await;
    assert_eq!(
        end,
        death("K14", Cause::Cancelled, Some(exit_signal(9)), "")
    );
    assert!(took >= Duration::from_millis(500), "took {took:?}");
}

#[tokio::test]
async fn a_runtime_that_closes_its_stdout_on_sigterm_is_still_sigkilled_after_the_grace() {
    let script = format!(
        "trap 'exec >&-' TERM; echo {}; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, took) = kill_sh(
        "K15",
        &script,
        &[(Cause::Cancelled, Duration::from_millis(300))],
    )
    .await;
    assert_eq!(
        end,
        death("K15", Cause::Cancelled, Some(exit_signal(9)), "")
    );
    assert!(took >= Duration::from_millis(300), "took {took:?}");
}

/// `sh`: wait until `file` is in the worktree. The wait also ends when the
/// worktree is gone, so that no script outlives a test that failed. It ends
/// after 180 s too, so that none outlives for long a test that was killed:
/// nextest kills a test at 120 s (`.config/nextest.toml`), and a killed test
/// leaves its worktree.
fn sh_until(file: &str) -> String {
    format!(
        "n=0; until [ -e {file} ] || [ ! -e \"$PWD\" ] || [ $n -ge 3600 ]; \
         do n=$((n + 1)); sleep 0.05; done"
    )
}

/// Issue 11: the end of the stream is not the end of the run.
#[tokio::test]
async fn a_runtime_that_closed_its_stdout_and_runs_on_ends_on_a_kills_sigterm() {
    let script = format!(
        "echo {}; exec >&-; : > closed; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, _) = kill_sh_once(
        "K16",
        &script,
        Some("closed"),
        &[(Cause::Cancelled, common::LONG_GRACE)],
    )
    .await;
    assert_eq!(
        end,
        death("K16", Cause::Cancelled, Some(exit_signal(15)), "")
    );
}

#[tokio::test]
async fn a_runtime_that_closed_its_stdout_and_ignores_sigterm_is_sigkilled_after_the_grace() {
    let script = format!(
        "trap '' TERM; echo {}; exec >&-; : > closed; {}",
        init_line(),
        sh_until("the-kill")
    );
    let (end, took) = kill_sh_once(
        "K17",
        &script,
        Some("closed"),
        &[(Cause::BudgetExceeded, Duration::from_millis(300))],
    )
    .await;
    assert_eq!(
        end,
        death("K17", Cause::BudgetExceeded, Some(exit_signal(9)), "")
    );
    assert!(took >= Duration::from_millis(300), "took {took:?}");
}

/// `sh`: start a background `sh` through `launch` that holds the runtime's
/// stdout open until `released` is in the worktree, and wait until its pid
/// is in `background.pid`.
fn sh_background(launch: &str) -> String {
    format!(
        "{launch} sh -c 'echo $$ > background.tmp; mv background.tmp background.pid; {}' & {}",
        sh_until("released"),
        sh_until("background.pid")
    )
}

/// `sh`: wait until `hold_stdout` has the stdout of this process.
fn sh_held() -> String {
    format!(
        "echo $$ > runtime.tmp; mv runtime.tmp runtime.pid; {}",
        sh_until("held")
    )
}

/// Opens the stdout of the runtime of `job`, which runs `sh_held`. The test is
/// then a process that is not below the runtime and holds its stdout.
async fn hold_stdout(rig: &Rig, job: &str) -> std::fs::File {
    let pid_file = rig.worktree(job).join("runtime.pid");
    appears(&pid_file).await;
    let pid = std::fs::read_to_string(pid_file).unwrap();
    let stdout = std::fs::OpenOptions::new()
        .write(true)
        .open(format!("/proc/{}/fd/1", pid.trim()))
        .unwrap();
    std::fs::write(rig.worktree(job).join("held"), "").unwrap();
    stdout
}

/// The pid of the process that `sh_background` started in the run of `job`.
fn background_pid(rig: &Rig, job: &str) -> i32 {
    std::fs::read_to_string(rig.worktree(job).join("background.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// Runs `script` as runtime `sh` to the attempt's end, then waits until the
/// process that its `sh_background` started has gone; within 30 s. The
/// worktree is still there then, so the process did not end by itself.
async fn run_ends_background(job: &str, script: &str) -> Vec<Body> {
    let rig = Rig::new(vec![("sh", sh(script))]);
    let (run, _tx) = rig.start(rig.assign(job, "sh", &json!({})));
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    gone(background_pid(&rig, job)).await;
    assert!(rig.worktree(job).exists());
    rig.bodies()
}

/// Waits until runtime `pid` has exited, without yielding. In a
/// `current_thread` test the attempt's task reads nothing meanwhile, so all
/// that the runtime wrote is still in the pipe at its exit.
fn exits_unread(pid: i32) {
    let deadline = Instant::now() + common::WAIT;
    while common::alive(pid) {
        assert!(Instant::now() < deadline, "the runtime runs on");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The `job_seq` of each tool use among `bodies`.
fn tool_use_seqs(bodies: &[Body]) -> Vec<u64> {
    bodies
        .iter()
        .filter_map(|b| {
            if let Body::RuntimeEvent(RuntimeEvent {
                job_seq,
                kind: Some(Kind::ToolUse(_)),
                ..
            }) = b
            {
                Some(*job_seq)
            } else {
                None
            }
        })
        .collect()
}

/// Runs `script`, which begins with `sh_held`, as runtime `sh` to the
/// attempt's end, while the test holds the runtime's stdout.
async fn run_with_outsider(job: &str, script: &str) -> (Rig, Vec<Body>) {
    let rig = Rig::new(vec![("sh", sh(script))]);
    let (run, _tx) = rig.start(rig.assign(job, "sh", &json!({})));
    let _held = hold_stdout(&rig, job).await;
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    let bodies = rig.bodies();
    (rig, bodies)
}

fn finish_line() -> String {
    sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap())
}

/// Issue 25: the runtime's exit ends the run, whoever still holds its
/// stdout (§7.6).
#[tokio::test]
async fn a_run_ends_with_its_result_while_another_process_holds_stdout() {
    let script = format!(
        "{}; echo {}; echo {}",
        sh_held(),
        init_line(),
        finish_line()
    );
    let (rig, bodies) = run_with_outsider("A25-1", &script).await;
    let (_, started) = started_of(&rig, "A25-1", &bodies);
    assert_eq!(
        bodies[..bodies.len() - 1],
        [accept("A25-1"), started, init_event("A25-1", 0, "sess-1")]
    );
    let Some(Body::Result(r)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    assert_eq!(
        (r.payload_json.as_slice(), r.exit.clone()),
        (
            br#"{"outcome":"finish"}"#.as_slice(),
            Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            })
        )
    );
}

#[tokio::test]
async fn a_run_without_a_result_dies_with_its_exit_while_another_process_holds_stdout() {
    let script = format!("{}; echo {}; exit 3", sh_held(), init_line());
    let (rig, bodies) = run_with_outsider("A25-2", &script).await;
    let (_, started) = started_of(&rig, "A25-2", &bodies);
    assert_eq!(
        bodies,
        [
            accept("A25-2"),
            started,
            init_event("A25-2", 0, "sess-1"),
            death("A25-2", Cause::Unknown, Some(exit_code(3)), ""),
        ]
    );
}

/// The runtime writes three quarters of a pipe and exits while the daemon
/// reads nothing. All of it is read after the exit.
///
/// The attempt's task runs on the test's thread (`current_thread`), so it
/// reads nothing while the test waits for the exit without yielding.
#[tokio::test(flavor = "current_thread")]
async fn a_run_loses_none_of_the_output_that_is_in_the_pipe_when_the_runtime_exits() {
    let stream = tempfile::NamedTempFile::new().unwrap();
    let script = format!(
        "{}; {}; exec cat {}",
        sh_held(),
        sh_until("go"),
        stream.path().display()
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, _tx) = rig.start(rig.assign("A25-3", "sh", &json!({})));
    let bodies = rig
        .until(|b| b.iter().any(|b| matches!(b, Body::Started(_))))
        .await;
    let (pid, _) = started_of(&rig, "A25-3", &bodies);
    let pipe = hold_stdout(&rig, "A25-3").await;
    // Four times the size a pipe starts with: what the daemon takes at the
    // exit follows the pipe's size, whatever that is.
    let default = fcntl(&pipe, FcntlArg::F_GETPIPE_SZ).unwrap();
    fcntl(&pipe, FcntlArg::F_SETPIPE_SZ(default * 4)).unwrap();
    let capacity = usize::try_from(fcntl(&pipe, FcntlArg::F_GETPIPE_SZ).unwrap()).unwrap();
    assert_eq!(capacity, usize::try_from(default).unwrap() * 4);

    let line = |step: Value| format!("{}\n", step.get("emit").unwrap());
    let finish = line(result(&json!({"outcome": "finish"})));
    let mut lines = line(init("sess-1"));
    let mut sent = Vec::new();
    loop {
        let id = format!("tu-{}", sent.len());
        let turn = line(assistant(&format!("msg-{}", sent.len()), "Bash", &id));
        if lines.len() + turn.len() + finish.len() > capacity / 4 * 3 {
            break;
        }
        lines.push_str(&turn);
        sent.push(id);
    }
    lines.push_str(&finish);
    std::fs::write(stream.path(), lines).unwrap();
    std::fs::write(rig.worktree("A25-3").join("go"), "").unwrap();
    exits_unread(pid);

    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    let bodies = rig.bodies();
    let tool_uses: Vec<String> = bodies
        .iter()
        .filter_map(|b| {
            if let Body::RuntimeEvent(RuntimeEvent {
                kind: Some(Kind::ToolUse(t)),
                ..
            }) = b
            {
                Some(t.tool_use_id.clone())
            } else {
                None
            }
        })
        .collect();
    assert!(!sent.is_empty(), "a pipe of {capacity} bytes");
    assert!(tool_uses == sent, "{} tool uses arrived", tool_uses.len());
    assert!(matches!(bodies.last(), Some(Body::Result(_))));
}

#[tokio::test]
async fn a_kill_ends_a_run_while_another_process_holds_stdout() {
    let script = format!(
        "trap '' TERM; {}; echo {}; {}",
        sh_held(),
        init_line(),
        sh_until("the-kill")
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let kill = [(Cause::Cancelled, Duration::from_millis(300))];
    let ((end, took), _held) =
        tokio::join!(kill_run(&rig, "K25", None, &kill), hold_stdout(&rig, "K25"));
    assert_eq!(
        end,
        death("K25", Cause::Cancelled, Some(exit_signal(9)), "")
    );
    assert!(took >= Duration::from_millis(300), "took {took:?}");
}

/// The group's kill at the exit reaches a process that dropped the marker.
#[tokio::test]
async fn a_process_of_the_runtimes_group_is_gone_after_the_runtimes_exit() {
    let script = format!(
        "{}; echo {}; echo {}",
        sh_background("env -u FC_ATTEMPT"),
        init_line(),
        finish_line()
    );
    let bodies = run_ends_background("G28", &script).await;
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
}

/// The marker's kill at the exit reaches a process that left the group.
#[tokio::test]
async fn a_marked_process_outside_the_group_is_gone_after_the_runtimes_exit() {
    let script = format!(
        "{}; echo {}; echo {}",
        sh_background("setsid"),
        init_line(),
        finish_line()
    );
    let bodies = run_ends_background("M28", &script).await;
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
}

/// `sh`: start `launch` as a daemon does, in a session of its own and with its
/// parent gone, and wait until its pid is in `<name>.pid`. It ends when
/// `released` is in the worktree.
fn sh_daemon(name: &str, launch: &str) -> String {
    format!("(setsid {launch} &); {}", sh_until(&format!("{name}.pid")))
}

/// `sh_daemon` that hides its environment, as `ssh-agent` does.
fn sh_hidden() -> String {
    sh_daemon(
        "hidden",
        &format!("{FAKE} --hide \"$PWD/hidden.pid\" \"$PWD/released\""),
    )
}

/// `sh_daemon` with an empty environment.
fn sh_cleaned() -> String {
    let script = format!(
        "echo $$ > cleaned.tmp; mv cleaned.tmp cleaned.pid; {}",
        sh_until("released")
    );
    sh_daemon("cleaned", &format!("env -i /bin/sh -c '{script}'"))
}

/// The pid in `<name>.pid` in the worktree of `job`.
fn daemon_pid(rig: &Rig, job: &str, name: &str) -> i32 {
    let file = rig.worktree(job).join(format!("{name}.pid"));
    std::fs::read_to_string(file)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// A process that is not below a runtime. It runs for as long as this lives,
/// and says whether something ended it.
struct Stranger(std::process::Child);

impl Stranger {
    fn new() -> Self {
        let mut sleep = std::process::Command::new("sleep");
        Self(sleep.arg("600").env_clear().spawn().unwrap())
    }

    /// One that carries `marker`, as the git processes of a judged head do.
    fn marked(marker: &str) -> Self {
        let mut sleep = std::process::Command::new("sleep");
        Self(sleep.arg("600").env("FC_ATTEMPT", marker).spawn().unwrap())
    }

    fn pid(&self) -> i32 {
        i32::try_from(self.0.id()).unwrap()
    }

    fn lives(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Stranger {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

/// Issue 66. The run ends as one of `claude -p` does: with its stdin.
#[tokio::test]
async fn processes_that_hide_or_cleaned_their_environment_are_gone_after_a_result() {
    let mut stranger = Stranger::new();
    let script = format!(
        "{}; {}; echo {}; echo {}; exec cat",
        sh_hidden(),
        sh_cleaned(),
        init_line(),
        finish_line()
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let bodies = rig.run(rig.assign("F66-1", "sh", &json!({}))).await;
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
    gone(daemon_pid(&rig, "F66-1", "hidden")).await;
    gone(daemon_pid(&rig, "F66-1", "cleaned")).await;
    assert!(rig.worktree("F66-1").exists());
    assert!(stranger.lives());
}

#[tokio::test]
async fn a_process_that_hides_its_environment_is_gone_after_a_kill() {
    let mut stranger = Stranger::new();
    let script = format!(
        "{}; echo {}; {}",
        sh_hidden(),
        init_line(),
        sh_until("the-kill")
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let kill = [(Cause::Cancelled, Duration::from_secs(20))];
    let (end, _) = kill_run(&rig, "F66-2", None, &kill).await;
    assert_eq!(
        end,
        death("F66-2", Cause::Cancelled, Some(exit_signal(15)), "")
    );
    gone(daemon_pid(&rig, "F66-2", "hidden")).await;
    assert!(rig.worktree("F66-2").exists());
    assert!(stranger.lives());
}

/// The runtime starts the process in the grace of its kill, and is killed
/// after it.
#[tokio::test]
async fn a_hidden_process_that_was_started_in_the_grace_of_a_kill_is_gone() {
    let script = format!(
        "trap '' TERM; echo {}; {}; {}; {}",
        init_line(),
        sh_until("go"),
        sh_hidden(),
        sh_until("the-kill")
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, control) = rig.start(rig.assign("F66-3", "sh", &json!({})));
    rig.until(has_init).await;
    let kill = Control::Kill {
        cause: Cause::Cancelled,
        grace: Duration::from_secs(5),
    };
    control.send(kill).unwrap();
    // The daemon has taken the kill once it takes what comes after it.
    control.send(Control::Directive("x".into())).unwrap();
    rig.until(|b| b.iter().any(is_delivered)).await;
    std::fs::write(rig.worktree("F66-3").join("go"), "").unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the kill ends the run")
        .unwrap();
    gone(daemon_pid(&rig, "F66-3", "hidden")).await;
    assert!(rig.worktree("F66-3").exists());
}

fn is_delivered(body: &Body) -> bool {
    let Body::RuntimeEvent(event) = body else {
        return false;
    };
    matches!(event.kind, Some(Kind::DirectiveDelivered(_)))
}

#[tokio::test]
async fn a_process_that_hides_its_environment_is_gone_after_a_crash() {
    let script = format!("{}; echo {}; exit 3", sh_hidden(), init_line());
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let bodies = rig.run(rig.assign("F66-4", "sh", &json!({}))).await;
    assert_eq!(
        bodies.last().unwrap(),
        &death("F66-4", Cause::Unknown, Some(exit_code(3)), "")
    );
    gone(daemon_pid(&rig, "F66-4", "hidden")).await;
    assert!(rig.worktree("F66-4").exists());
}

/// A run that tests a daemon starts one, with runtimes that carry the other
/// daemon's marker. The run started them, so they end with it.
#[tokio::test]
async fn what_a_daemon_in_a_run_started_is_gone_after_the_run() {
    let inner = format!("{}; {}", sh_hidden(), sh_until("released"));
    let script = format!(
        "setsid {} exec /some/other/work:X-1/a1 sh -c '{inner}' & {}; echo {}; echo {}",
        env!("CARGO_BIN_EXE_factory-daemon"),
        sh_until("hidden.pid"),
        init_line(),
        finish_line()
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let bodies = rig.run(rig.assign("F66-5", "sh", &json!({}))).await;
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
    gone(daemon_pid(&rig, "F66-5", "hidden")).await;
    assert!(rig.worktree("F66-5").exists());
}

/// `claude` does not wait for a process that it did not start, and neither
/// does `sleep`. A shell in the run asks with `kill -0` whether such a process
/// has ended, and a zombie would answer that it has not.
#[tokio::test]
async fn a_process_that_lost_its_parent_leaves_no_zombie_while_the_run_goes_on() {
    let orphan = "sh -c 'echo $$ > o.tmp; mv o.tmp orphan.pid; exec true'";
    let script = format!("({orphan} &); echo {}; exec sleep 180", init_line());
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, control) = rig.start(rig.assign("F66-7", "sh", &json!({})));
    appears(&rig.worktree("F66-7").join("orphan.pid")).await;
    let proc = format!("/proc/{}", daemon_pid(&rig, "F66-7", "orphan"));
    let reaped = common::eventually(|| !Path::new(&proc).exists()).await;
    let runs_on = !run.is_finished();
    let kill = Control::Kill {
        cause: Cause::Cancelled,
        grace: Duration::from_secs(20),
    };
    control.send(kill).unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the kill ends the run")
        .unwrap();
    assert_eq!((reaped, runs_on), (true, true));
}

/// The looks for the marker at the end of the first process hang, and are
/// stopped for the result resume.
#[tokio::test]
async fn a_hidden_process_of_the_first_run_is_gone_when_its_result_is_resumed() {
    let StuckRead { procs, .. } = stuck_read();
    let script = format!(
        "if [ ! -e first ]; then : > first; {hidden}; echo {init}; echo {no_result}; \
         else {until_go}; echo {init}; echo {finish}; fi",
        hidden = sh_hidden(),
        init = init_line(),
        no_result = sh_line(result(&Value::Null).get("emit").unwrap()),
        until_go = sh_until("go"),
        finish = finish_line(),
    );
    let rig = Rig::with_procs(vec![("sh", sh(&script))], procs);
    let (run, _tx) = rig.start(rig.assign("F66-8", "sh", &json!({})));
    appears(&rig.worktree("F66-8").join("hidden.pid")).await;
    gone(daemon_pid(&rig, "F66-8", "hidden")).await;
    std::fs::write(rig.worktree("F66-8").join("go"), "").unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the resume ends the attempt")
        .unwrap();
    let bodies = rig.bodies();
    let Some(Body::Result(result)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    assert!(result.result_resumed);
}

/// Something ends the process between the daemon and the runtime. The group
/// and the marker still find what the run left.
#[tokio::test]
async fn a_run_whose_reaper_is_killed_ends_with_its_processes() {
    let script = format!(
        "{}; {}; echo {}; {}",
        "echo $$ > r.tmp; mv r.tmp runtime.pid",
        sh_background("setsid"),
        init_line(),
        sh_until("the-kill")
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, _tx) = rig.start(rig.assign("F66-9", "sh", &json!({})));
    let bodies = rig.until(has_init).await;
    let (reaper, _) = started_of(&rig, "F66-9", &bodies);
    kill(Pid::from_raw(reaper), Signal::SIGKILL).unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the end of the reaper ends the run")
        .unwrap();
    assert_eq!(
        rig.bodies().last().unwrap(),
        &death("F66-9", Cause::Unknown, Some(exit_signal(9)), "")
    );
    gone(daemon_pid(&rig, "F66-9", "runtime")).await;
    gone(background_pid(&rig, "F66-9")).await;
    assert!(rig.worktree("F66-9").exists());
}

/// The daemon that started the run is gone. What it left ends by itself once
/// the next daemon has ended the runtime, and also when no daemon does.
#[tokio::test]
async fn a_hidden_process_of_an_orphan_is_gone_with_it() {
    let rig = Rig::new(vec![]);
    let job = "F66-6";
    std::fs::create_dir_all(rig.worktree(job)).unwrap();
    // The second process starts in the grace.
    let late = sh_daemon(
        "late",
        &format!("{FAKE} --hide \"$PWD/late.pid\" \"$PWD/released\""),
    );
    let script = format!(
        "cd {}; trap '{late}' TERM; {}; echo ready; {}; {}",
        rig.worktree(job).display(),
        sh_hidden(),
        sh_until("the-kill"),
        sh_until("the-kill")
    );
    let mut exec = Command::new(env!("CARGO_BIN_EXE_factory-daemon"));
    exec.args(["exec", &marker_of(&rig, job), "sh", "-c", &script]);
    let mut reaper = ready(exec, true).await;
    let pid = Pid::from_raw(pid_of(&reaper));
    // A terminal signals the group of the daemon, which the reaper is in.
    while getpgid(Some(pid)) != getpgid(None) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for signal in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP] {
        kill(pid, signal).unwrap();
    }
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&reaper)));
    attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, Duration::from_secs(3)).await;
    assert_eq!(reaper.wait().await.unwrap().signal(), Some(9));
    // It ends after all that was below it.
    for name in ["hidden", "late"] {
        assert!(!common::alive(daemon_pid(&rig, job, name)), "{name}");
    }
    assert!(rig.worktree(job).exists());
}

fn turn_line() -> String {
    assistant("msg-1", "Bash", "tu-1")
        .get("emit")
        .unwrap()
        .to_string()
}

/// A line that is not UTF-8 counts as a line that is not JSON: it takes its
/// `job_seq`, and the lines after it are read.
#[tokio::test]
async fn a_line_that_is_not_utf8_is_passed_over_while_the_runtime_runs() {
    let script = format!(
        "echo {}; printf '\\377\\n'; echo '{}'; {}; echo {}",
        init_line(),
        turn_line(),
        sh_until("go"),
        finish_line()
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, _tx) = rig.start(rig.assign("U28-1", "sh", &json!({})));
    let bodies = rig.until(|b| !tool_use_seqs(b).is_empty()).await;
    assert_eq!(tool_use_seqs(&bodies), [2]);
    std::fs::write(rig.worktree("U28-1").join("go"), "").unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    let bodies = rig.bodies();
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
}

/// The same line, in what the pipe holds at the runtime's exit.
///
/// 500 lines come before it. While the pipe has a line and the runtime has
/// exited, the attempt takes either first, so it may read some lines before
/// it sees the exit. It does not read 500.
#[tokio::test(flavor = "current_thread")]
async fn a_line_that_is_not_utf8_is_passed_over_in_what_the_pipe_holds_at_the_exit() {
    let stream = tempfile::NamedTempFile::new().unwrap();
    let script = format!("{}; exec cat {}", sh_until("go"), stream.path().display());
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, _tx) = rig.start(rig.assign("U28-2", "sh", &json!({})));
    let bodies = rig
        .until(|b| b.iter().any(|b| matches!(b, Body::Started(_))))
        .await;
    let (pid, _) = started_of(&rig, "U28-2", &bodies);
    let mut lines = "x\n".repeat(500).into_bytes();
    lines.extend_from_slice(b"\xff\n");
    lines.extend_from_slice(format!("{}\n", turn_line()).as_bytes());
    lines.extend_from_slice(
        format!(
            "{}\n",
            result(&json!({"outcome": "finish"})).get("emit").unwrap()
        )
        .as_bytes(),
    );
    std::fs::write(stream.path(), lines).unwrap();
    std::fs::write(rig.worktree("U28-2").join("go"), "").unwrap();
    exits_unread(pid);

    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    let bodies = rig.bodies();
    assert_eq!(tool_use_seqs(&bodies), [501]);
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
}

/// A directive longer than any pipe's buffer.
fn long_directive() -> String {
    "checkpoint ".repeat(200_000)
}

fn inits(bodies: &[Body]) -> usize {
    bodies
        .iter()
        .filter(|b| matches!(b, Body::RuntimeEvent(e) if matches!(e.kind, Some(Kind::Init(_)))))
        .count()
}

/// Issue 11: a runtime that does not read its stdin leaves the directive
/// waiting in the pipe, and the attempt goes on.
#[tokio::test]
async fn a_directive_that_a_runtime_never_reads_stops_neither_events_nor_a_kill() {
    let script = format!(
        "echo {init}; {go}; echo {init}; {kill}",
        init = init_line(),
        go = sh_until("go"),
        kill = sh_until("the-kill"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A19-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive(long_directive())).unwrap();
    std::fs::write(rig.worktree("A19-1").join("go"), "").unwrap();
    rig.until(|b| inits(b) == 2).await;
    tx.send(Control::Kill {
        cause: Cause::Cancelled,
        grace: common::LONG_GRACE,
    })
    .unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("a kill ends the run")
        .unwrap();
    let bodies = rig.bodies();
    let (_, started) = started_of(&rig, "A19-1", &bodies);
    assert_eq!(
        bodies,
        [
            accept("A19-1"),
            started,
            init_event("A19-1", 0, "sess-1"),
            init_event("A19-1", 1, "sess-1"),
            death("A19-1", Cause::Cancelled, Some(exit_signal(15)), ""),
        ]
    );
}

/// The pipe takes a long directive in pieces. It is delivered once the
/// runtime has read all of it, and not before.
#[tokio::test]
async fn a_directive_longer_than_the_pipe_is_delivered_whole_once_the_runtime_reads_it() {
    let script = format!(
        "echo {init}; {go1}; echo {init}; {go2}; head -n 2 > got; echo {result}",
        init = init_line(),
        go1 = sh_until("go1"),
        go2 = sh_until("go2"),
        result = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let wt = rig.worktree("A20-1");
    let (run, tx) = rig.start(rig.assign("A20-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive(long_directive())).unwrap();
    std::fs::write(wt.join("go1"), "").unwrap();
    rig.until(|b| inits(b) == 2).await;
    std::fs::write(wt.join("go2"), "").unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    let (_, started) = started_of(&rig, "A20-1", &bodies);
    assert_eq!(
        bodies[..bodies.len() - 1],
        [
            accept("A20-1"),
            started,
            init_event("A20-1", 0, "sess-1"),
            init_event("A20-1", 1, "sess-1"),
            event(
                "A20-1",
                2,
                Kind::DirectiveDelivered(DirectiveDelivered {
                    channel: "stdin".into()
                })
            ),
        ]
    );
    assert!(matches!(bodies.last(), Some(Body::Result(_))));
    let got = std::fs::read_to_string(wt.join("got")).unwrap();
    let sent = [
        attempt::user_line("{}"),
        attempt::user_line(&long_directive()),
    ]
    .concat();
    assert!(got == sent, "the runtime read {} bytes", got.len());
}

#[tokio::test]
async fn a_directive_to_a_runtime_that_closed_its_stdin_is_not_delivered_and_the_run_goes_on() {
    let script = format!(
        "exec <&-; echo {init}; {go}; echo {init}; echo {result}",
        init = init_line(),
        go = sh_until("go"),
        result = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A21-1", "sh", &json!({})));
    rig.until(has_init).await;
    // Longer than the pipe: a fork of another test can hold the read end open
    // for a moment, and a short line would then be taken whole.
    tx.send(Control::Directive(long_directive())).unwrap();
    std::fs::write(rig.worktree("A21-1").join("go"), "").unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    let (_, started) = started_of(&rig, "A21-1", &bodies);
    assert_eq!(
        bodies[..bodies.len() - 1],
        [
            accept("A21-1"),
            started,
            init_event("A21-1", 0, "sess-1"),
            init_event("A21-1", 1, "sess-1"),
        ]
    );
    assert!(matches!(bodies.last(), Some(Body::Result(_))));
}

/// How many directives the daemon reported as delivered.
fn delivered(bodies: &[Body]) -> usize {
    let is_one = |b: &&Body| matches!(b, Body::RuntimeEvent(e) if matches!(e.kind, Some(Kind::DirectiveDelivered(_))));
    bodies.iter().filter(is_one).count()
}

/// A line of `sh` that ends a run with this `outcome`.
fn echo_outcome(outcome: &str) -> String {
    let emit = result(&json!({ "outcome": outcome }));
    format!("echo {}", sh_line(emit.get("emit").unwrap()))
}

#[tokio::test]
async fn a_directive_is_written_to_stdin_as_a_user_message() {
    let script = format!(
        "read -r prompt; echo {init}; read -r d; printf '%s\\n' \"$d\" > got; {finish}",
        init = init_line(),
        finish = echo_outcome("finish"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A15-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("look at the tests".into()))
        .unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    let (_, started) = started_of(&rig, "A15-1", &bodies);
    assert_eq!(
        bodies[..bodies.len() - 1],
        [
            accept("A15-1"),
            started,
            init_event("A15-1", 0, "sess-1"),
            event(
                "A15-1",
                1,
                Kind::DirectiveDelivered(DirectiveDelivered {
                    channel: "stdin".into()
                })
            ),
        ]
    );
    assert!(matches!(bodies.last(), Some(Body::Result(_))));
    assert_eq!(
        std::fs::read_to_string(rig.worktree("A15-1").join("got")).unwrap(),
        attempt::user_line("look at the tests")
    );
}

#[tokio::test]
async fn a_directive_after_the_result_is_not_delivered() {
    let script = format!(
        "read -r prompt; echo {init}; {finish}; echo {init}; {go}",
        init = init_line(),
        finish = echo_outcome("finish"),
        go = sh_until("go"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A22-1", "sh", &json!({})));
    rig.until(|b| inits(b) == 2).await;
    tx.send(Control::Directive("too late".into())).unwrap();
    std::fs::write(rig.worktree("A22-1").join("go"), "").unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    assert_eq!(delivered(&bodies), 0);
    let Some(Body::Result(r)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    assert_eq!(r.exit.clone().unwrap().code, Some(0));
}

/// Flow 5 §8.2: a directive that `claude -p` takes from its stdin and did not
/// read before its result starts a new turn. That turn changes nothing: the
/// result is the one before it, and the run ends.
#[tokio::test]
async fn a_directive_that_crosses_the_result_changes_neither_the_result_nor_the_end() {
    let script = format!(
        "again() {{ {checkpoint}; sleep 0.3; exit 7; }}; trap again TERM; \
         read -r prompt; echo {init}; read -r d; {finish}; {wait}",
        init = init_line(),
        finish = echo_outcome("finish"),
        checkpoint = echo_outcome("checkpoint"),
        wait = sh_until("never"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A23-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    run.await.unwrap();
    assert_eq!(
        payload_and_exit(&rig),
        (r#"{"outcome":"finish"}"#.to_owned(), exit_code(7))
    );
}

/// The run was not told anything: its background command ended after its
/// first result.
#[tokio::test]
async fn a_run_that_works_on_after_its_result_is_judged_by_its_last_one() {
    let script = format!(
        "read -r prompt; echo {init}; {first}; sleep 0.2; {second}",
        init = init_line(),
        first = echo_outcome("finish"),
        second = echo_outcome("checkpoint"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, _tx) = rig.start(rig.assign("A27-1", "sh", &json!({})));
    run.await.unwrap();
    assert_eq!(
        payload_and_exit(&rig),
        (r#"{"outcome":"checkpoint"}"#.to_owned(), exit_code(0))
    );
}

/// The payload of the result that the attempt ended with, and its exit.
fn payload_and_exit(rig: &Rig) -> (String, Exit) {
    let bodies = rig.bodies();
    let result = bodies.last().and_then(|body| {
        if let Body::Result(r) = body {
            Some(r)
        } else {
            None
        }
    });
    let result = result.expect("the attempt ends with a result");
    let mut exit = result.exit.clone().expect("the exit of the run");
    exit.runtime_subtype.clear();
    let payload = String::from_utf8_lossy(&result.payload_json).into_owned();
    (payload, exit)
}

/// The work is done and paid for, whatever the kill is for.
#[tokio::test]
async fn a_kill_after_the_result_ends_the_run_and_keeps_its_result() {
    for (n, cause) in [Cause::BudgetExceeded, Cause::Unknown, Cause::Cancelled]
        .into_iter()
        .enumerate()
    {
        let script = format!(
            "read -r prompt; echo {init}; {finish}; cat; touch closed; {wait}",
            init = init_line(),
            finish = echo_outcome("finish"),
            wait = sh_until("never"),
        );
        let rig = Rig::new(vec![("sh", sh(&script))]);
        let job = format!("A28-{n}");
        kill_run(&rig, &job, Some("closed"), &[(cause, common::LONG_GRACE)]).await;
        assert_eq!(
            payload_and_exit(&rig),
            (r#"{"outcome":"finish"}"#.to_owned(), exit_signal(15))
        );
    }
}

/// Such a result is asked for once more, and a run that was killed is not.
#[tokio::test]
async fn a_kill_after_a_result_nested_too_deep_is_a_death_and_starts_no_second_run() {
    let nested: Value = serde_json::from_str(&["[".repeat(70), "]".repeat(70)].concat()).unwrap();
    let script = format!(
        "echo start >> starts; read -r prompt; echo {init}; echo {too_deep}; cat; touch closed; \
         {wait}",
        init = init_line(),
        too_deep = sh_line(result(&nested).get("emit").unwrap()),
        wait = sh_until("never"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let kill = (Cause::Cancelled, common::LONG_GRACE);
    let (last, _) = kill_run(&rig, "A31-1", Some("closed"), &[kill]).await;
    let exit = Exit {
        runtime_subtype: "success".into(),
        ..exit_signal(15)
    };
    assert_eq!(last, death("A31-1", Cause::Cancelled, Some(exit), ""));
    assert_eq!(
        std::fs::read_to_string(rig.worktree("A31-1").join("starts")).unwrap(),
        "start\n"
    );
}

/// The clock of the daemon stands still but for its timers, so the 30 s take
/// no time here.
#[tokio::test]
async fn a_told_run_that_ignores_the_sigterm_after_its_result_is_sigkilled_after_30_s() {
    let script = format!(
        "trap 'touch asked' TERM; read -r prompt; echo {init}; read -r d; {finish}; {wait}",
        init = init_line(),
        finish = echo_outcome("finish"),
        wait = sh_until("never"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A29-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    appears(&rig.worktree("A29-1").join("asked")).await;
    tokio::time::pause();
    let asked = tokio::time::Instant::now();
    run.await.unwrap();
    assert!(asked.elapsed() >= Duration::from_secs(25));
    assert_eq!(
        payload_and_exit(&rig),
        (r#"{"outcome":"finish"}"#.to_owned(), exit_signal(9))
    );
}

/// The kill has asked it already, and its grace runs.
#[tokio::test]
async fn a_told_run_that_is_being_killed_gets_no_second_sigterm_for_its_result() {
    let script = format!(
        "trap 'echo asked >> asked' TERM; read -r prompt; echo {init}; read -r d; touch told; \
         {asked}; {finish}; sleep 0.5; wc -l < asked > times",
        init = init_line(),
        asked = sh_until("asked"),
        finish = echo_outcome("finish"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A30-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    let worktree = rig.worktree("A30-1");
    appears(&worktree.join("told")).await;
    let kill = Control::Kill {
        cause: Cause::BudgetExceeded,
        grace: common::LONG_GRACE,
    };
    tx.send(kill).unwrap();
    run.await.unwrap();
    let times = std::fs::read_to_string(worktree.join("times")).unwrap();
    assert_eq!(times.trim(), "1");
    let bodies = rig.bodies();
    let Some(Body::Death(died)) = bodies.last() else {
        panic!("no death: {bodies:#?}");
    };
    assert_eq!(died.cause(), Cause::BudgetExceeded);
}

/// A directive that is still unread at the turn ceiling would start a new
/// turn, and the runtime counts the turns of that one from zero.
#[tokio::test]
async fn a_directive_that_crosses_the_turn_ceiling_gives_the_run_no_more_turns() {
    let out_of_turns = json!({"type": "result", "subtype": "error_max_turns",
        "session_id": "sess-1", "structured_output": null});
    let script = format!(
        "read -r prompt; echo {init}; read -r d; echo {out_of_turns}; \
         n=0; while [ $n -lt 40 ]; do n=$((n + 1)); sleep 0.05; done; {checkpoint}",
        init = init_line(),
        out_of_turns = sh_line(&out_of_turns),
        checkpoint = echo_outcome("checkpoint"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A26-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    let Some(Body::Death(death)) = bodies.last() else {
        panic!("no death: {bodies:#?}");
    };
    assert_eq!(death.cause(), Cause::BudgetExceeded);
}

/// A session that was opened again sends the directive again.
#[tokio::test]
async fn a_second_directive_of_a_run_is_not_delivered() {
    let script = format!(
        "read -r prompt; echo {init}; read -r d; echo {init}; {go}; {finish}",
        init = init_line(),
        go = sh_until("go"),
        finish = echo_outcome("finish"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A24-1", "sh", &json!({})));
    rig.until(has_init).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    rig.until(|b| inits(b) == 2).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    std::fs::write(rig.worktree("A24-1").join("go"), "").unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    assert_eq!(delivered(&bodies), 1);
    assert!(matches!(bodies.last(), Some(Body::Result(_))));
}

/// §7.4: the resume is asked for the result alone.
#[tokio::test]
async fn a_directive_does_not_reach_the_result_resume() {
    let script = format!(
        "read -r prompt; echo {init}; if [ ! -e once ]; then touch once; {none}; exit 0; fi; \
         {go}; {finish}",
        init = init_line(),
        none = format_args!(
            "echo {}",
            sh_line(result(&Value::Null).get("emit").unwrap())
        ),
        go = sh_until("go"),
        finish = echo_outcome("finish"),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let (run, tx) = rig.start(rig.assign("A25-1", "sh", &json!({})));
    rig.until(|b| inits(b) == 2).await;
    tx.send(Control::Directive("hand over".into())).unwrap();
    std::fs::write(rig.worktree("A25-1").join("go"), "").unwrap();
    run.await.unwrap();
    let bodies = rig.bodies();
    assert_eq!(delivered(&bodies), 0);
    let Some(Body::Result(r)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    assert!(r.result_resumed);
}

#[tokio::test]
async fn a_runtime_carries_its_attempts_marker_and_only_the_allowed_environment() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("env");
    let script = format!(
        "env > {}; echo {}",
        seen.display(),
        sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap())
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    rig.run(rig.assign("A16-1", "sh", &json!({}))).await;
    let env = std::fs::read_to_string(&seen).unwrap();
    let marker = format!(
        "FC_ATTEMPT={}",
        attempt::marker(&rig.ctx.cfg, &key("A16-1"))
    );
    assert!(env.lines().any(|l| l == marker), "{env}");
    // The test runner's own variables stay behind.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    assert!(!env.contains("CARGO_PKG_NAME="), "{env}");
}

#[test]
fn a_user_line_is_one_stream_json_user_message() {
    assert_eq!(
        attempt::user_line("say \"hi\""),
        "{\"message\":{\"content\":\"say \\\"hi\\\"\",\"role\":\"user\"},\"parent_tool_use_id\":null,\"type\":\"user\"}\n"
    );
}

#[tokio::test]
async fn a_branch_whose_remote_cannot_be_read_is_attested_with_no_head() {
    let script = format!(
        "git config remote.origin.url /nonexistent/remote.git; echo {init}; echo {result}; cat >/dev/null",
        init = init_line(),
        result = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let bodies = rig.run(rig.assign("A17-1", "sh", &json!({}))).await;
    let Some(Body::Result(r)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    let b = r.branch.clone().unwrap();
    assert_eq!(
        (b.branch.as_str(), b.remote_head_sha.as_str(), b.absent),
        ("task/A17-1", "", false),
        "a failed read does not say that the branch is not there"
    );
}

/// `sh`: puts `script` in the place of the remote of `rig`, behind a line in
/// `tries` for each time that git asks it.
fn sh_remote(rig: &Rig, script: &str) -> String {
    let d = rig.dir.path().display();
    let path = rig.dir.path().join("remote.sh");
    std::fs::write(&path, format!("echo try >> {d}/tries\n{script}\n")).unwrap();
    format!(
        "git config protocol.ext.allow always; git config remote.origin.url 'ext::sh {d}/remote.sh'"
    )
}

fn tries(rig: &Rig) -> usize {
    let tries = std::fs::read_to_string(rig.dir.path().join("tries")).unwrap_or_default();
    tries.lines().count()
}

/// Every process whose command line names the remote of `sh_remote`.
fn asking(rig: &Rig) -> Vec<String> {
    let remote = rig.dir.path().join("remote.sh").display().to_string();
    let processes = std::fs::read_dir("/proc").unwrap().flatten();
    processes
        .filter_map(|p| std::fs::read(p.path().join("cmdline")).ok())
        .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
        .filter(|line| line.contains(&remote))
        .collect()
}

/// The payload and the attested head of the `Result` that ends `bodies`.
fn attested(bodies: &[Body]) -> (String, String) {
    let result = |body: &Body| {
        if let Body::Result(r) = body {
            Some(r.clone())
        } else {
            None
        }
    };
    let r = bodies.last().and_then(result).expect("a Result at the end");
    (
        String::from_utf8(r.payload_json.clone()).unwrap(),
        r.branch.unwrap().remote_head_sha,
    )
}

const FINISHED: &str = r#"{"outcome":"finish"}"#;

/// A rig whose runtime `sh` gives its result at once, and the run of `job`
/// with a remote that runs `script`. `try_s` limits each try to read it.
fn rig_with_remote(job: &str, script: &str, try_s: u32) -> (Rig, Assign) {
    let run = format!("sh ../../../run.sh; echo {}", finish_line());
    let rig = Rig::with_config(
        vec![("sh", sh(&run))],
        Procs::default(),
        &format!("{NO_SAMPLES}\nremote_head_try_s = {try_s}"),
    );
    let setup = format!("git push -q origin HEAD\n{}\n", sh_remote(&rig, script));
    std::fs::write(rig.dir.path().join("run.sh"), setup).unwrap();
    let assign = rig.assign(job, "sh", &json!({}));
    (rig, assign)
}

/// Issue 75: the result of a run does not wait for a remote that hangs.
#[tokio::test]
async fn a_remote_that_never_answers_costs_a_result_its_head_and_nothing_else() {
    let (rig, assign) = rig_with_remote("A75-1", "exec sleep 600", 1);
    let run = tokio::time::timeout(common::WAIT, rig.run(assign));
    let bodies = run.await.expect("the run ends");
    assert_eq!(attested(&bodies), (FINISHED.into(), String::new()));
    assert_eq!(tries(&rig), 3);
    assert_eq!(asking(&rig), Vec::<String>::new());
}

#[tokio::test]
async fn a_remote_that_answers_at_the_third_try_attests_its_head() {
    let (rig, assign) = rig_with_remote("A75-2", "", 30);
    let script = format!(
        "[ $(wc -l < {}) -ge 3 ] && exec git upload-pack {}",
        rig.dir.path().join("tries").display(),
        rig.remote.display()
    );
    sh_remote(&rig, &script);
    let bodies = rig.run(assign).await;
    assert_eq!(attested(&bodies), (FINISHED.into(), rig.base_sha.clone()));
    assert_eq!(tries(&rig), 3);
}

/// A kill gives the read its grace. The run is over, so its result stands.
#[tokio::test]
async fn a_kill_ends_the_wait_for_a_remote_and_the_result_is_reported() {
    let (rig, assign) = rig_with_remote("A75-3", "exec sleep 600", 60);
    let (run, control) = rig.start(assign);
    appears(&rig.dir.path().join("tries")).await;
    control.send(Control::Directive("more".into())).unwrap();
    let grace = Duration::from_millis(500);
    let cause = Cause::Cancelled;
    let killed = Instant::now();
    control.send(Control::Kill { cause, grace }).unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the kill ends the attempt")
        .unwrap();
    assert!(killed.elapsed() >= grace, "took {:?}", killed.elapsed());
    assert_eq!(attested(&rig.bodies()), (FINISHED.into(), String::new()));
    assert_eq!(tries(&rig), 1);
    let deadline = Instant::now() + common::WAIT;
    while !asking(&rig).is_empty() {
        assert!(Instant::now() < deadline, "left behind: {:?}", asking(&rig));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A run that judges a head starts beside the checkout and the diff, in a
/// directory that is no repository. It gets no MCP server, and nothing is
/// attested for it: it has no branch.
#[tokio::test]
async fn a_run_that_judges_a_head_starts_beside_its_checkout_and_attests_no_branch() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let script = format!(
        "{{ pwd; ls; git -C head rev-parse HEAD; }} > {seen}; echo {init}; echo {result}; cat >/dev/null",
        seen = seen.display(),
        init = init_line(),
        result = sh_line(result(&json!({"verdict": "pass"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let head = rig.change();
    let mut assign = rig.assign("J-7", "sh", &json!({}));
    assign.worktree = Some(Worktree {
        branch: String::new(),
        start_from_sha: head.clone(),
        judged_head: true,
        ..assign.worktree.unwrap()
    });

    let bodies = rig.run(assign).await;

    let at = rig.worktree("J-7").display().to_string();
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        format!("{at}\nbase.diff\nhead\n{head}\n")
    );
    let started = bodies.iter().find_map(|body| {
        let Body::Started(started) = body else {
            return None;
        };
        Some((
            started.worktree_path.clone(),
            started.branch.clone(),
            started.base_sha.clone(),
        ))
    });
    assert_eq!(started, Some((at, String::new(), head)));
    let Some(Body::Result(result)) = bodies.last() else {
        panic!("no result: {bodies:#?}");
    };
    assert_eq!(result.branch, None);
    assert_eq!(
        serde_json::from_slice::<Value>(&result.payload_json).unwrap(),
        json!({"verdict": "pass"})
    );
    let servers = rig.ctx.cfg.state_dir.join("runs/J-7.a1/mcp.json");
    assert_eq!(
        std::fs::read_to_string(servers).unwrap(),
        r#"{"mcpServers":{}}"#
    );
}

/// The errors of a result quote what the run returned, and the CLI reads the
/// file that an `@path` in a prompt names, without a tool call and past the
/// run's read boundary. So the resume of a run that judges a head names a
/// file that holds the errors, and its line holds no word of them. A worker
/// has a shell, so its prompt is no boundary, and its line holds the errors.
#[tokio::test]
async fn the_resume_of_a_run_that_judges_a_head_names_a_file_and_holds_no_word_of_the_errors() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let invalid = json!({"type": "result", "subtype": "error_during_execution",
        "errors": ["unknown variant `@/etc/passwd`"]});
    // Each run records the line it is fed. It ends with a valid result when
    // it finds the file, which is in the resume of the judged head only.
    let script = format!(
        "head -n 1 >> {seen}; echo {init}; \
         if [ -e last-failure.txt ]; then echo {valid}; else echo {invalid}; fi; cat >/dev/null",
        seen = seen.display(),
        init = init_line(),
        valid = sh_line(result(&json!({"verdict": "pass"})).get("emit").unwrap()),
        invalid = sh_line(&invalid),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let mut judged = rig.assign("J-8", "sh", &json!({}));
    judged.worktree = Some(Worktree {
        branch: String::new(),
        start_from_sha: rig.change(),
        judged_head: true,
        ..judged.worktree.unwrap()
    });

    let of_the_judged_head = rig.run(judged).await;
    let of_the_worker = rig.run(rig.assign("A19-1", "sh", &json!({}))).await;

    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        [
            "{}",
            "submit your result: the file `last-failure.txt` says what was wrong with the last one",
            "{}",
            "submit your result: unknown variant `@/etc/passwd`",
        ]
        .map(attempt::user_line)
        .concat()
    );
    assert_eq!(
        std::fs::read_to_string(rig.worktree("J-8").join("last-failure.txt")).unwrap(),
        "unknown variant `@/etc/passwd`\n"
    );
    let Some(Body::Result(result)) = of_the_judged_head.last() else {
        panic!("no result: {of_the_judged_head:#?}");
    };
    assert!(result.result_resumed);
    let Some(Body::Death(death)) = of_the_worker.last() else {
        panic!("no death: {of_the_worker:#?}");
    };
    assert_eq!(
        (death.cause, death.schema_errors_json.as_str()),
        (
            Cause::InvalidResult as i32,
            r#"["unknown variant `@/etc/passwd`"]"#
        )
    );
    assert!(!rig.worktree("A19-1").join("last-failure.txt").exists());
}

#[tokio::test]
async fn an_attempt_whose_record_cannot_be_written_still_reports() {
    let rig = Rig::new(vec![]);
    let attempts = rig.dir.path().join("state/attempts");
    std::fs::set_permissions(&attempts, std::fs::Permissions::from_mode(0o500)).unwrap();
    let bodies = rig.run(rig.assign("A18-1", "claude-cli", &json!({}))).await;
    std::fs::set_permissions(&attempts, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        bodies,
        [Body::Reject(Reject {
            job_id: "A18-1".into(),
            attempt: 1,
            reason: Reason::RuntimeUnavailable as i32,
            detail: "runtime `claude-cli` is not available".into(),
        })]
    );
    assert_eq!(rig.record("A18-1"), None);
}

// ---------- kill_orphan ----------

/// `sh -c script` carrying the marker `marker`, in a process group of its
/// own when `own_group`, once it has printed its first line: a script sets
/// its traps before that. A daemon from before the reaper started such a one.
async fn orphan(script: &str, marker: &str, own_group: bool) -> tokio::process::Child {
    let mut sh = Command::new("sh");
    sh.args(["-c", script]).env("FC_ATTEMPT", marker);
    ready(sh, own_group).await
}

/// `c` once it has printed its first line, in a process group of its own when
/// `own_group`.
async fn ready(mut c: Command, own_group: bool) -> tokio::process::Child {
    c.stdout(std::process::Stdio::piped()).kill_on_drop(true);
    if own_group {
        c.process_group(0);
    }
    let mut child = c.spawn().unwrap();
    let mut ready = String::new();
    tokio::io::AsyncBufReadExt::read_line(
        &mut tokio::io::BufReader::new(child.stdout.as_mut().unwrap()),
        &mut ready,
    )
    .await
    .unwrap();
    assert_eq!(ready, "ready\n");
    child
}

/// The script of an `orphan` that runs `first`, says that it is ready, and
/// waits for its kill.
fn sh_ready(first: &str) -> String {
    format!("{first}; echo ready; {}", sh_until("the-kill"))
}

/// The record of orphan `job`, written to the ledger.
fn orphan_record(rig: &Rig, job: &str, phase: Phase) -> AttemptRecord {
    let rec = AttemptRecord {
        key: key(job),
        task_id: job.into(),
        repo: "r".into(),
        phase,
    };
    rig.ctx.ledger.put(&rec).unwrap();
    rec
}

fn started_phase(rig: &Rig, job: &str, pgid: i32) -> Phase {
    Phase::Started {
        placed: rig.placed(job),
        pgid,
        pid: pgid,
        started_at_ms: 1,
    }
}

fn orphan_death(job: &str, cause: Cause) -> Body {
    Body::Death(Death {
        job_id: job.into(),
        attempt: 1,
        cause: cause as i32,
        ..Death::default()
    })
}

fn pid_of(child: &tokio::process::Child) -> i32 {
    i32::try_from(child.id().unwrap()).unwrap()
}

/// The marker `rig`'s daemon gives attempt 1 of `job`.
fn marker_of(rig: &Rig, job: &str) -> String {
    attempt::marker(&rig.ctx.cfg, &key(job))
}

#[tokio::test]
async fn an_orphan_that_ends_on_sigterm_gets_its_grace() {
    let rig = Rig::new(vec![]);
    let job = "O1";
    let mut child = orphan(&sh_ready("trap 'exit 7' TERM"), &marker_of(&rig, job), true).await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&child)));
    let (status, ()) = tokio::time::timeout(common::WAIT, async {
        tokio::join!(
            child.wait(),
            attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, common::LONG_GRACE)
        )
    })
    .await
    .expect("the kill ends with the orphan");
    assert_eq!(status.unwrap().code(), Some(7));
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
    assert_eq!(
        rig.record(job).unwrap().phase,
        Phase::Ended {
            placed: Some(rig.placed(job))
        }
    );
}

/// The grace belongs to the orphan: while it runs, the daemon looks again
/// and again whether the group is gone, and sends no SIGKILL. The orphan
/// here ends on SIGTERM only when the test lets it, after the fourth look.
/// A daemon that gave no grace would have killed it after the third.
#[tokio::test]
async fn an_orphan_that_takes_its_time_to_end_on_sigterm_is_not_sigkilled_within_the_grace() {
    let passes = Arc::new(AtomicUsize::new(0));
    let procs = Procs {
        environ: counted_reads(&passes),
        ..Procs::default()
    };
    let rig = Rig::with_procs(vec![], procs);
    let job = "O8";
    let go = rig.dir.path().join("go");
    let until_go = sh_until(&go.display().to_string());
    let script = sh_ready(&format!("trap '{until_go}; exit 7' TERM"));
    let mut child = orphan(&script, &marker_of(&rig, job), true).await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&child)));
    let let_go = async {
        let deadline = Instant::now() + common::WAIT;
        while passes.load(Ordering::SeqCst) < 4 {
            assert!(Instant::now() < deadline, "the daemon does not look again");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        std::fs::write(&go, "").unwrap();
    };
    let (status, (), ()) = tokio::join!(
        child.wait(),
        attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, common::LONG_GRACE),
        let_go
    );
    assert_eq!(status.unwrap().code(), Some(7));
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
}

#[tokio::test]
async fn an_orphan_that_ignores_sigterm_is_sigkilled_after_the_grace() {
    let rig = Rig::new(vec![]);
    let job = "O2";
    let mut child = orphan(&sh_ready("trap '' TERM"), &marker_of(&rig, job), true).await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&child)));
    let at = Instant::now();
    let (status, ()) = tokio::join!(
        child.wait(),
        attempt::kill_orphan(&rig.ctx, rec, Cause::Cancelled, Duration::from_millis(300))
    );
    assert_eq!(status.unwrap().signal(), Some(9));
    assert!(at.elapsed() >= Duration::from_millis(300));
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::Cancelled)]);
}

#[tokio::test]
async fn the_marker_sweep_kills_the_attempts_processes_and_not_another_attempts_or_daemons() {
    let rig = Rig::new(vec![]);
    let job = "O3";
    let mut marked = orphan(&sh_ready(":"), &marker_of(&rig, job), true).await;
    // Attempt 11 of the same job, and attempt 1 of the same job under a
    // second daemon.
    let mut other_attempt = orphan(
        &sh_ready(":"),
        &attempt::marker(
            &rig.ctx.cfg,
            &AttemptKey {
                job_id: job.into(),
                attempt: 11,
            },
        ),
        false,
    )
    .await;
    let other_rig = Rig::new(vec![]);
    let mut other_daemon = orphan(&sh_ready(":"), &marker_of(&other_rig, job), false).await;
    let rec = orphan_record(
        &rig,
        job,
        Phase::Accepted {
            placed: rig.placed(job),
        },
    );
    attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, Duration::from_secs(20)).await;
    let swept = tokio::time::timeout(common::WAIT, marked.wait())
        .await
        .expect("the marked process is gone");
    assert_eq!(swept.unwrap().signal(), Some(9));
    assert_eq!(
        (
            other_attempt.try_wait().unwrap(),
            other_daemon.try_wait().unwrap()
        ),
        (None, None),
        "the other attempt's and the other daemon's processes live"
    );
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
}

/// The pgid in the ledger is from before a daemon restart, and maybe a
/// reboot: the kernel may have given it to a process of the user's that has
/// nothing to do with the attempt.
#[tokio::test]
async fn a_ledger_pgid_that_now_names_an_unrelated_group_is_not_signalled() {
    let rig = Rig::new(vec![]);
    let job = "O5";
    let mut unrelated = orphan(
        &sh_ready("trap 'exit 7' TERM"),
        "/some/other/work:X-1/a1",
        true,
    )
    .await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&unrelated)));

    attempt::kill_orphan(
        &rig.ctx,
        rec,
        Cause::CoreRestart,
        Duration::from_millis(300),
    )
    .await;

    assert_eq!(
        unrelated.try_wait().unwrap(),
        None,
        "the unrelated process group was signalled"
    );
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
}

/// A process of the attempt that left the attempt's group, as a shell's
/// job control makes them, does not make another group the attempt's.
#[tokio::test]
async fn a_marked_process_outside_the_ledger_group_is_swept_and_the_group_is_left_alone() {
    let rig = Rig::new(vec![]);
    let job = "O6";
    let mut unrelated = orphan(&sh_ready("trap 'exit 7' TERM"), "", true).await;
    let mut escaped = orphan(&sh_ready(":"), &marker_of(&rig, job), true).await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&unrelated)));

    attempt::kill_orphan(
        &rig.ctx,
        rec,
        Cause::CoreRestart,
        Duration::from_millis(300),
    )
    .await;

    assert_eq!(escaped.wait().await.unwrap().signal(), Some(9));
    assert_eq!(unrelated.try_wait().unwrap(), None);
}

#[tokio::test]
async fn an_orphan_whose_group_is_gone_is_still_reported_dead() {
    let rig = Rig::new(vec![]);
    let job = "O4";
    let mut gone = orphan("echo ready", &marker_of(&rig, job), true).await;
    let pgid = pid_of(&gone);
    gone.wait().await.unwrap();
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pgid));
    let killed = attempt::kill_orphan(&rig.ctx, rec, Cause::HostLost, common::LONG_GRACE);
    tokio::time::timeout(common::WAIT, killed)
        .await
        .expect("a group that is gone gets no grace");
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::HostLost)]);
}

// ---------- a walk that a read holds up ----------

/// The reads of `/proc`, with the passes over it counted in `passes`: every
/// pass begins with process 1.
fn counted_reads(passes: &Arc<AtomicUsize>) -> Environ {
    let passes = passes.clone();
    Arc::new(move |pid| {
        if pid == 1 {
            passes.fetch_add(1, Ordering::SeqCst);
        }
        std::fs::read(format!("/proc/{pid}/environ"))
    })
}

/// Holds up the reads of a process table, as a process that is stuck in the
/// kernel holds up the reads of `/proc`. The drop lets them go, so no read
/// outlives a test that failed.
struct Hold(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);

impl Hold {
    fn set(&self, stuck: bool) {
        let (is_stuck, changed) = &*self.0;
        *is_stuck.lock().unwrap() = stuck;
        changed.notify_all();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// A process table whose reads hang while `hold` is set, which it is from
/// the start. A kill waits 100 ms for its walks. `passes` counts the passes
/// that began and got their first read.
struct StuckRead {
    procs: Procs,
    hold: Hold,
    passes: Arc<AtomicUsize>,
}

fn stuck_read() -> StuckRead {
    let hold = Hold(Arc::new((true.into(), std::sync::Condvar::new())));
    let passes = Arc::new(AtomicUsize::new(0));
    let (gate, reads) = (hold.0.clone(), counted_reads(&passes));
    let environ: Environ = Arc::new(move |pid| {
        let (is_stuck, changed) = &*gate;
        drop(changed.wait_while(is_stuck.lock().unwrap(), |stuck| *stuck));
        reads(pid)
    });
    StuckRead {
        procs: Procs {
            environ,
            walk_limit: Duration::from_millis(100),
        },
        hold,
        passes,
    }
}

/// A process table that holds process `only` and no other. The first pass
/// over it answers. From the second pass on the reads hang, until `hold` is
/// cleared, and `hung` says when they begin to. A look waits 500 ms for an
/// answer. `held_up` counts the passes that began while the reads hung.
///
/// No test may need a look to be in time. With `first_look_has_no_limit` the
/// first one cannot be late. A later one that is late on a slow machine
/// counts as held up, and the next one follows it: the table is small so
/// that one of them is in time.
struct LateHold {
    procs: Procs,
    hold: Hold,
    only: Arc<AtomicI32>,
    held_up: Arc<AtomicUsize>,
    hung: Arc<tokio::sync::Notify>,
}

/// Stops the clock until the reads of `table` hang. Tokio's stopped clock
/// stands while a blocking task runs, so the look before the hang runs into
/// no limit, however slow the machine is. From the hang on the clock runs,
/// and every look runs into its limit, because its read does not return.
/// The caller polls the future this returns beside the kill.
fn first_look_has_no_limit(hung: &tokio::sync::Notify) -> impl Future<Output = ()> {
    tokio::time::pause();
    async {
        hung.notified().await;
        tokio::time::resume();
    }
}

fn held_from_the_second_pass() -> LateHold {
    let hold = Hold(Arc::new((false.into(), std::sync::Condvar::new())));
    let only = Arc::new(AtomicI32::new(0));
    let held_up = Arc::new(AtomicUsize::new(0));
    let hung = Arc::new(tokio::sync::Notify::new());
    let environ: Environ = Arc::new({
        let (gate, only, held_up) = (hold.0.clone(), only.clone(), held_up.clone());
        let hung = hung.clone();
        let passes = AtomicUsize::new(0);
        move |pid| {
            let (is_stuck, changed) = &*gate;
            let mut stuck = is_stuck.lock().unwrap();
            // Every pass begins with process 1.
            if pid == 1 {
                if passes.fetch_add(1, Ordering::SeqCst) == 1 {
                    *stuck = true;
                    hung.notify_one();
                }
                if *stuck {
                    held_up.fetch_add(1, Ordering::SeqCst);
                }
            }
            drop(changed.wait_while(stuck, |stuck| *stuck));
            if pid == only.load(Ordering::SeqCst) {
                std::fs::read(format!("/proc/{pid}/environ"))
            } else {
                Ok(Vec::new())
            }
        }
    });
    LateHold {
        procs: Procs {
            environ,
            walk_limit: Duration::from_millis(500),
        },
        hold,
        only,
        held_up,
        hung,
    }
}

/// Issue 35: the result resume carries the marker of the run before it. The
/// walk at the end of that run was held up past its limit. When its read
/// comes free, the resume runs, and the walk must not kill it.
#[tokio::test]
async fn a_walk_that_was_held_up_does_not_kill_the_result_resume() {
    let StuckRead {
        procs,
        hold,
        passes,
    } = stuck_read();
    let script = format!(
        "if [ ! -e first ]; then : > first; echo {init}; echo {no_result}; \
         else : > resumed; {until_go}; echo {init}; echo {finish}; fi",
        init = init_line(),
        no_result = sh_line(result(&Value::Null).get("emit").unwrap()),
        until_go = sh_until("go"),
        finish = finish_line(),
    );
    let rig = Rig::with_procs(vec![("sh", sh(&script))], procs);
    let job = "W1";
    let (run, _tx) = rig.start(rig.assign(job, "sh", &json!({})));
    appears(&rig.worktree(job).join("resumed")).await;
    hold.set(false);
    // The walk makes three passes. Its second began after the resume did,
    // and is over once the third begins.
    let deadline = Instant::now() + common::WAIT;
    while passes.load(Ordering::SeqCst) < 3 {
        assert!(Instant::now() < deadline, "the walk does not go on");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::fs::write(rig.worktree(job).join("go"), "").unwrap();
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the resume ends the attempt")
        .unwrap();
    let bodies = rig.bodies();
    let Some(Body::Result(mut r)) = bodies.last().cloned() else {
        panic!("no result: {bodies:#?}");
    };
    assert!(r.branch.as_mut().unwrap().read_at.take().is_some());
    assert_eq!(
        r,
        RunResult {
            job_id: job.into(),
            attempt: 1,
            payload_json: br#"{"outcome":"finish"}"#.to_vec(),
            exit: Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            }),
            totals: Some(Totals {
                turns: 2,
                input_tokens: 6,
                output_tokens: 100,
                cache_read_tokens: 200,
                cache_write_tokens: 40,
                cost_usd_estimate: 0.02,
            }),
            branch: Some(BranchAttestation {
                repo: rig.remote.display().to_string(),
                branch: format!("task/{job}"),
                remote_head_sha: String::new(),
                read_at: None,
                absent: true,
            }),
            result_resumed: true,
            raw_tail_ref: String::new(),
        }
    );
}

/// Nothing has to live after the last run of an attempt, so its walks go on
/// when the read comes free, and kill a marked process outside the group.
#[tokio::test]
async fn a_walk_that_was_held_up_at_the_last_run_kills_once_its_read_comes_free() {
    let StuckRead { procs, hold, .. } = stuck_read();
    let script = format!("echo {}; echo {}", init_line(), finish_line());
    let rig = Rig::with_procs(vec![("sh", sh(&script))], procs);
    let job = "W4";
    let stray = Stranger::marked(&marker_of(&rig, job));
    let (run, _tx) = rig.start(rig.assign(job, "sh", &json!({})));
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the runtime's exit ends the run")
        .unwrap();
    let bodies = rig.bodies();
    assert!(
        matches!(bodies.last(), Some(Body::Result(_))),
        "{bodies:#?}"
    );
    let pid = stray.pid();
    assert!(common::alive(pid), "the walk is held up");
    hold.set(false);
    gone(pid).await;
    assert!(rig.worktree(job).exists());
}

/// The walks at the end of a run were held up and then stopped for the
/// resume. The resume cannot be spawned, so no walks of its end follow, and
/// the daemon walks once more: a marked process outside the group still dies
/// when the read comes free.
#[tokio::test]
async fn a_resume_that_cannot_be_spawned_leaves_no_marked_process_of_the_first_run() {
    let StuckRead { procs, hold, .. } = stuck_read();
    let script = format!(
        "echo {}; echo {}",
        init_line(),
        sh_line(result(&Value::Null).get("emit").unwrap()),
    );
    let rig = Rig::with_procs(vec![("sh", Arc::new(NoResume(sh(&script))))], procs);
    let job = "W5";
    let stray = Stranger::marked(&marker_of(&rig, job));
    let (run, _tx) = rig.start(rig.assign(job, "sh", &json!({})));
    tokio::time::timeout(common::WAIT, run)
        .await
        .expect("the resume that cannot start ends the attempt")
        .unwrap();
    assert_eq!(
        rig.bodies().last().unwrap(),
        &death(
            job,
            Cause::InvalidResult,
            Some(Exit {
                code: Some(0),
                signal: None,
                runtime_subtype: "success".into(),
            }),
            r#"["resume spawn: No such file or directory (os error 2)"]"#
        )
    );
    let pid = stray.pid();
    assert!(common::alive(pid), "the walks are held up");
    hold.set(false);
    gone(pid).await;
    assert!(rig.worktree(job).exists());
}

/// The reads hang during the grace, and every look at the group is held up.
/// Such a look does not say that the group is gone. The daemon looks again,
/// and the process ends by itself within the grace once the reads are free.
#[tokio::test]
async fn an_orphan_keeps_its_grace_while_the_looks_at_its_group_are_held_up() {
    let LateHold {
        procs,
        hold,
        only,
        held_up,
        hung,
    } = held_from_the_second_pass();
    let rig = Rig::with_procs(vec![], procs);
    let job = "W6";
    let go = rig.dir.path().join("go");
    let until_go = sh_until(&go.display().to_string());
    let script = sh_ready(&format!("trap '{until_go}; exit 7' TERM"));
    let mut child = orphan(&script, &marker_of(&rig, job), true).await;
    only.store(pid_of(&child), Ordering::SeqCst);
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&child)));
    let clock = first_look_has_no_limit(&hung);
    let let_go = async {
        clock.await;
        // A daemon that takes such a look for "gone" makes three of them:
        // this one, the one before the SIGKILL, and the walk for the marker.
        let deadline = Instant::now() + common::WAIT;
        while held_up.load(Ordering::SeqCst) < 4 {
            assert!(Instant::now() < deadline, "the grace ended on a look");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        hold.set(false);
        std::fs::write(&go, "").unwrap();
    };
    let (status, (), ()) = tokio::join!(
        child.wait(),
        attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, Duration::from_secs(60)),
        let_go
    );
    assert_eq!(status.unwrap().code(), Some(7));
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
}

/// The reads hang from the SIGTERM on, past the grace. A look that is held
/// up is no answer, so the group gets no SIGKILL. The walks kill by the
/// marker when the reads come free.
#[tokio::test]
async fn an_orphan_gets_no_sigkill_on_a_look_at_its_group_that_is_held_up() {
    let LateHold {
        procs,
        hold,
        only,
        hung,
        ..
    } = held_from_the_second_pass();
    let rig = Rig::with_procs(vec![], procs);
    let job = "W7";
    let got_term = rig.dir.path().join("got-term");
    let script = sh_ready(&format!("trap ': > {}' TERM", got_term.display()));
    let mut child = orphan(&script, &marker_of(&rig, job), true).await;
    only.store(pid_of(&child), Ordering::SeqCst);
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&child)));
    let grace = Duration::from_millis(200);
    tokio::join!(
        first_look_has_no_limit(&hung),
        attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, grace)
    );
    appears(&got_term).await;
    assert_eq!(child.try_wait().unwrap(), None, "the looks are held up");
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
    hold.set(false);
    let swept = tokio::time::timeout(common::WAIT, child.wait())
        .await
        .expect("the marked process is gone");
    assert_eq!(swept.unwrap().signal(), Some(9));
}

/// The look whether the group in the record is still the attempt's reads
/// `/proc` as a walk does. Held up, it gives no answer after its limit: the
/// group gets no signal, the death is reported, and the walks kill when the read
/// comes free.
#[tokio::test]
async fn an_orphan_whose_group_cannot_be_looked_up_gets_no_signal_and_is_reported_dead() {
    let StuckRead { procs, hold, .. } = stuck_read();
    let rig = Rig::with_procs(vec![], procs);
    let job = "W3";
    let mut marked = orphan(&sh_ready("trap 'exit 7' TERM"), &marker_of(&rig, job), true).await;
    let rec = orphan_record(&rig, job, started_phase(&rig, job, pid_of(&marked)));
    attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, Duration::from_secs(20)).await;
    assert_eq!(marked.try_wait().unwrap(), None, "the walk is held up");
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
    hold.set(false);
    let swept = tokio::time::timeout(common::WAIT, marked.wait())
        .await
        .expect("the marked process is gone");
    // A SIGTERM to the group would have ended it with code 7.
    assert_eq!(swept.unwrap().signal(), Some(9));
}

/// No resume follows the kill of an attempt from before a restart, so its
/// walk goes on when the read comes free. Only this kill reaches the git
/// processes of a judged placement that outlived their daemon (flow 5
/// §3.10), and they carry the marker as this process does.
#[tokio::test]
async fn an_orphans_walk_that_was_held_up_kills_once_its_read_comes_free() {
    let StuckRead { procs, hold, .. } = stuck_read();
    let rig = Rig::with_procs(vec![], procs);
    let job = "W2";
    let mut marked = orphan(&sh_ready(":"), &marker_of(&rig, job), false).await;
    let rec = orphan_record(&rig, job, Phase::Assigned);
    attempt::kill_orphan(&rig.ctx, rec, Cause::CoreRestart, Duration::from_secs(20)).await;
    assert_eq!(marked.try_wait().unwrap(), None, "the walk is held up");
    assert_eq!(rig.bodies(), [orphan_death(job, Cause::CoreRestart)]);
    hold.set(false);
    let swept = tokio::time::timeout(common::WAIT, marked.wait())
        .await
        .expect("the marked process is gone");
    assert_eq!(swept.unwrap().signal(), Some(9));
}

#[test]
fn an_attempts_marker_and_mcp_config_name_it() {
    let rig = Rig::new(vec![]);
    let k = key("J-1");
    assert_eq!(
        attempt::marker(&rig.ctx.cfg, &k),
        format!("{}:J-1/a1", rig.dir.path().join("work").display())
    );
    assert_eq!(
        attempt::mcp_config(&rig.ctx, &k),
        json!({"mcpServers": {"factory": {
            "type": "stdio",
            "command": env!("CARGO_BIN_EXE_factory-daemon"),
            "args": ["mcp", "--socket", rig.dir.path().join("state/mcp.sock"),
                     "--job", "J-1", "--attempt", "1"],
        }}})
    );
}

fn text_file(name: &str, text: &str) -> TextFile {
    TextFile {
        name: name.into(),
        text: text.into(),
    }
}

/// F5-J122: the run reads them from its worktree, no commit can hold them, and
/// they go with the worktree.
#[tokio::test]
async fn the_files_of_an_assignment_stand_beside_its_worktree_until_that_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let beside = fc_proto::beside::from_worktree(1);
    let script = format!(
        "{{ ls {beside}; cat {beside}/findings.txt; git status --porcelain; }} > {seen}; \
         echo {init}; echo {done}; cat >/dev/null",
        seen = seen.display(),
        init = init_line(),
        done = sh_line(result(&json!({"outcome": "finish"})).get("emit").unwrap()),
    );
    let rig = Rig::new(vec![("sh", sh(&script))]);
    let mut assign = rig.assign("J-9", "sh", &json!({}));
    let repo = {
        let worktree = assign.worktree.as_mut().unwrap();
        worktree.files = vec![
            text_file("findings.txt", "V-3.1\n"),
            text_file("task.txt", "T-1\n"),
        ];
        worktree.repo.clone()
    };
    let worktree = rig.worktree("J-9");
    let files = worktree.with_file_name("a1-files");
    // What a placement of the same attempt left before the daemon died.
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("old.txt"), "old").unwrap();

    rig.run(assign).await;

    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        "findings.txt\ntask.txt\nV-3.1\n"
    );
    assert!(files.exists());
    fc_daemon::git::remove(
        &rig.ctx.cfg,
        &repo,
        &worktree,
        "task/J-9",
        || Ok(Vec::new()),
    )
    .await
    .unwrap();
    assert!(!worktree.exists() && !files.exists());
}

#[tokio::test]
async fn an_assignment_without_files_has_no_directory_beside_its_worktree() {
    let rig = Rig::new(vec![("sh", sh("exit 1"))]);

    rig.run(rig.assign("J-9", "sh", &json!({}))).await;

    assert!(rig.worktree("J-9").exists());
    assert!(!rig.worktree("J-9").with_file_name("a1-files").exists());
}

/// The prompt names the files, so a run without them is not started, and its
/// worktree does not stay behind, also when it starts from a commit that origin does not have.
#[tokio::test]
async fn an_assignment_whose_files_cannot_be_written_is_rejected() {
    let commits = "git -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m x";
    let rig = Rig::new(vec![("sh", sh(commits))]);
    rig.run(rig.assign("J-8", "sh", &json!({}))).await;
    let unpushed = git(&rig.worktree("J-8"), &["rev-parse", "HEAD"]);
    assert_ne!(unpushed, rig.base_sha);
    let mut assign = rig.assign("J-9", "sh", &json!({}));
    let worktree = assign.worktree.as_mut().unwrap();
    worktree.start_from_sha = unpushed;
    worktree.files = vec![text_file("a.txt", "x"), text_file("no/such/dir", "x")];
    let before = rig.bodies().len();

    let bodies = rig.run(assign).await.split_off(before);

    let [Body::Reject(reject)] = bodies.as_slice() else {
        panic!("no reject: {bodies:#?}");
    };
    assert_eq!(reject.reason, Reason::WorktreeFailed as i32);
    let path = rig.worktree("J-9").with_file_name("a1-files/no/such/dir");
    let failed = format!("writing {}: ", path.display());
    assert!(reject.detail.starts_with(&failed), "{}", reject.detail);
    assert!(!rig.worktree("J-9").exists());
    assert!(!rig.worktree("J-9").with_file_name("a1-files").exists());
}
