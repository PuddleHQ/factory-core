//! The harness of the end-to-end tests: a `factory-core` process on an
//! embedded Postgres and a file GitHub, the `core` CLI as a library, and a
//! scripted daemon written against `fc-proto`.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]
#![allow(dead_code, reason = "each test binary uses part of this shared module")]

pub mod daemon;
pub mod page;
pub mod rig;

use fc_domain::{Event, EventBody, RepoName};
use fc_github::FileFake;
use fc_testkit::TestDb;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

pub const REPO: &str = "PuddleHQ/factory-core";
pub const BASE: &str = "0000000000000000000000000000000000000000";
pub const OPERATOR_TOKEN: &str = "fco_test_operator_token";
pub const USER_TOKEN: &str = "fco_test_user_token";

/// How long the core may take to start or to die. Only one that hangs reaches
/// it, also on a loaded machine. It is under the 120 s after which nextest ends
/// a test, so that the failure still shows the core's log. In the `mutants`
/// profile nextest ends the tests of `e2e` and `recovery` at 60 s too, so there
/// a wait of this length can end without the log.
pub const HANG: Duration = Duration::from_secs(60);

/// Whether `done` says yes within this time. A `done` that waits for an answer
/// that never comes does not hold it up.
pub async fn holds(within: Duration, mut done: impl AsyncFnMut() -> bool) -> bool {
    let polls = async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(within, polls).await.is_ok()
}

pub const CI: &str = r#"["ci"]"#;
pub const CI_AND_REVIEW: &str = r#"["ci", "review"]"#;
/// The tier of a review, on the scripted runtime.
pub const COMPLEX: &str = "[[tiers.complex]]\nruntime = \"fake\"\nmodel = \"scripted\"\n";

/// What a core and a daemon log as they die at `point`.
pub fn died_at(point: &str) -> String {
    format!("kill point {point}\n")
}

pub struct Harness {
    pub db: TestDb,
    pub dir: tempfile::TempDir,
    pub port: u16,
    pub fake: FileFake,
    core: Option<Child>,
    /// How many core processes ended on their own (an armed kill point).
    pub deaths: u32,
}

impl Harness {
    pub async fn new() -> Self {
        Self::with_config(CI, "").await
    }

    /// A harness whose core requires `checks`, a TOML list, and whose config
    /// ends with `extra`.
    pub async fn with_config(checks: &str, extra: &str) -> Self {
        Self::build(100, checks, extra).await
    }

    /// A harness whose core polls a repo with nothing landing every
    /// `poll_slow_ms`.
    pub async fn with_slow_poll(poll_slow_ms: u64) -> Self {
        Self::build(poll_slow_ms, CI, "").await
    }

    /// A harness whose core also requires `review`, and has a tier for it.
    pub async fn with_review() -> Self {
        Self::with_config(CI_AND_REVIEW, COMPLEX).await
    }

    /// A harness on a database of a server that the test can stop.
    pub fn on(db: TestDb) -> Self {
        Self::build_on(db, 100, CI, "")
    }

    async fn build(poll_slow_ms: u64, required_checks: &str, extra: &str) -> Self {
        let db = fc_testkit::test_db().await;
        Self::build_on(db, poll_slow_ms, required_checks, extra)
    }

    fn build_on(db: TestDb, poll_slow_ms: u64, required_checks: &str, extra: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fake = FileFake::open(dir.path().join("github.json"));
        fake.push(&RepoName::from(REPO), "master", BASE).unwrap();
        std::fs::write(dir.path().join("operator.token"), OPERATOR_TOKEN).unwrap();
        std::fs::write(dir.path().join("user.token"), USER_TOKEN).unwrap();
        // The first core binds a port of the OS's choosing; restarts reuse it.
        let port = 0;
        let config = format!(
            r#"listen = "127.0.0.1:{port}"
database_url = "{url}"
tls_dir = "{dir}/tls"
poll_fast_ms = 100
poll_slow_ms = {poll_slow_ms}
required_checks = {required_checks}
factory_repo = "{REPO}"
[github]
backend = "fake"
path = "{fake}"

[[operator_tokens]]
actor = "driver"
hash = "{hash}"

[[operator_tokens]]
actor = "user"
hash = "{user_hash}"

[[tiers.standard]]
runtime = "fake"
model = "scripted"
{extra}
"#,
            port = port,
            url = db.url,
            dir = dir.path().display(),
            fake = fake.path().display(),
            hash = fc_core::config::token_hash(OPERATOR_TOKEN),
            user_hash = fc_core::config::token_hash(USER_TOKEN),
        );
        std::fs::write(dir.path().join("core.toml"), config).unwrap();
        Self {
            db,
            dir,
            port,
            fake,
            core: None,
            deaths: 0,
        }
    }

    pub fn ca(&self) -> PathBuf {
        self.dir.path().join("tls/ca.pem")
    }

    pub fn endpoint(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    /// Starts `factory-core`, with `kill_at` armed when given, and waits
    /// until it answers.
    pub async fn start(&mut self, kill_at: Option<&str>) {
        let logged = self.spawn(kill_at);
        self.wait_up(logged, kill_at).await;
    }

    /// Starts `factory-core` and returns how long its log was before.
    pub fn spawn(&mut self, kill_at: Option<&str>) -> usize {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.path().join("core.log"))
            .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_factory-core"));
        command
            .args(["run", "--config"])
            .arg(self.dir.path().join("core.toml"))
            .env_remove(fc_core::kill::ENV)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true);
        if let Some(point) = kill_at {
            command.env(fc_core::kill::ENV, point);
        }
        let logged = self.log().len();
        self.core = Some(command.spawn().expect("factory-core starts"));
        logged
    }

    /// Waits until the core whose log begins at `logged` answers.
    pub async fn wait_up(&mut self, logged: usize, kill_at: Option<&str>) {
        let started = std::time::Instant::now();
        while started.elapsed() < HANG {
            if self.port == 0 {
                self.learn_port(logged);
            }
            // A core that takes the connection and says nothing is not up.
            let up = async || self.cli(&["status"]).await.is_ok();
            if self.port != 0 && tokio::time::timeout(HANG, up()).await == Ok(true) {
                return;
            }
            if self.exited() {
                let died_there = |point| self.log()[logged..].contains(&died_at(point));
                if kill_at.is_some_and(died_there) {
                    return; // before it answered: what it owed was due at once
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("factory-core did not come up:\n{}", self.log());
    }

    /// Reads the port the core logged after `from` and pins it in the
    /// config, so a restarted core listens where the daemon and CLI connect.
    fn learn_port(&mut self, from: usize) {
        let log = self.log();
        let Some(port) = log[from..]
            .lines()
            .find_map(|l| l.split(" listening on ").nth(1))
            .and_then(|addr| addr.rsplit(':').next()?.trim().parse().ok())
        else {
            return;
        };
        self.port = port;
        let path = self.dir.path().join("core.toml");
        let config = std::fs::read_to_string(&path).unwrap();
        let pinned = config.replacen("127.0.0.1:0\"", &format!("127.0.0.1:{port}\""), 1);
        std::fs::write(path, pinned).unwrap();
    }

    /// Whether the core process has ended; counts an ending it was not asked for.
    pub fn exited(&mut self) -> bool {
        let Some(core) = &mut self.core else {
            return true;
        };
        match core.try_wait().unwrap() {
            Some(_) => {
                self.core = None;
                self.deaths += 1;
                true
            }
            None => false,
        }
    }

    /// The process id of the core that runs.
    pub fn core_pid(&self) -> u32 {
        self.core.as_ref().and_then(Child::id).unwrap()
    }

    /// Waits until the core has died at its kill point.
    pub async fn wait_exit(&mut self) {
        let since = std::time::Instant::now();
        while !self.exited() {
            assert!(
                since.elapsed() < HANG,
                "factory-core did not die at its kill point:\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn stop(&mut self) {
        if let Some(mut core) = self.core.take() {
            core.kill().await.unwrap();
        }
    }

    /// The whole lines of the core's log. The core writes a line in pieces, so
    /// a test that polls the log can read it while the last line is half written.
    pub fn log(&self) -> String {
        let mut log = std::fs::read_to_string(self.dir.path().join("core.log")).unwrap_or_default();
        log.truncate(log.rfind('\n').map_or(0, |end| end + 1));
        log
    }

    /// `core task unstick` in a new surgery. A hard STOP holds the bug of that until it
    /// is dropped, so that only `task` runs.
    pub async fn unstick(&self, task: &str, reason: &str) {
        let user = async |args: &[&str]| self.cli_with("user.token", args).await.unwrap();
        let hard = ["--scope", "hard"];
        let until = ["--until", "2h", "--reason", "a surgery"];
        user(&[&["stop", "set"], &hard[..], &until].concat()).await;
        let opened = user(&["surgery", "open", "--reason", reason, "--tried", "retry"]).await;
        let surgery = opened.split_whitespace().nth(1).unwrap();
        let bug = opened.split_whitespace().next_back().unwrap();
        user(&["task", "drop", bug, "--reason", "not in this test"]).await;
        user(&["stop", "clear", "--scope", "hard"]).await;
        let unstick = ["task", "unstick", task, "--surgery", surgery];
        user(&[&unstick[..], &["--reason", reason]].concat()).await;
    }

    /// Runs the `core` CLI against this core with the driver's token.
    pub async fn cli(&self, args: &[&str]) -> Result<String, String> {
        self.cli_with("operator.token", args).await
    }

    /// As `cli`, with the token in this file.
    pub async fn cli_with(&self, token: &str, args: &[&str]) -> Result<String, String> {
        let token_file = self.dir.path().join(token);
        let ca = self.ca();
        let endpoint = self.endpoint();
        let mut command_line = vec![
            "core",
            "--endpoint",
            &endpoint,
            "--ca",
            ca.to_str().unwrap(),
            "--token-file",
            token_file.to_str().unwrap(),
        ];
        command_line.extend_from_slice(args);
        let cli = <fc_cli::Cli as clap::Parser>::try_parse_from(command_line)
            .map_err(|e| e.to_string())?;
        fc_cli::run(cli).await.map_err(|e| e.to_string())
    }

    /// Lets CI report on each head of the repo after `polls` polls of it.
    pub fn ci_after(&self, polls: u32) {
        self.fake
            .with_world(|world| {
                let repo = world.repos.get_mut(&RepoName::from(REPO));
                repo.unwrap().ci.polls = polls;
            })
            .unwrap();
    }

    pub async fn events(&self) -> Vec<Event> {
        self.db.store().await.load_events().await.unwrap()
    }
}

pub fn types(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(|e| e.body.type_name()).collect()
}

pub fn count(events: &[Event], pred: impl Fn(&EventBody) -> bool) -> usize {
    events.iter().filter(|e| pred(&e.body)).count()
}
