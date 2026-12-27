//! Runtime adapters (flow 5 §4). Both adapters speak `claude -p`'s
//! stream-json, so they differ only in the process they start; the stream
//! parser (`stream`) and the supervisor (`attempt`) are shared.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Context;
use fc_proto::hostlink::v1::{Assign, RuntimeInfo, Worktree};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::command::output_within;
use crate::config::RuntimeConfig;

/// The oldest `claude` the adapter runs (J103: the documented
/// `system/api_retry` `usage_limit` event).
pub const CLAUDE_MIN_VERSION: (u32, u32, u32) = (2, 1, 348);

/// How long `claude --version` and `mise which claude` may take. Without an answer the
/// daemon has no such runtime, until it asks again ([`Runtimes::keep_asking`]).
pub const CLAUDE_WITHIN: Duration = Duration::from_secs(60);

/// How long the daemon waits before it asks again, when no session begins meanwhile.
pub const ASK_AGAIN: Duration = Duration::from_mins(5);

const CLAUDE_CLI: &str = "claude-cli";

/// The turn cap of the bounded result resume (§7.4).
pub const RESUME_MAX_TURNS: u32 = 3;

/// Where an LLVM-instrumented binary writes its coverage counters.
const LLVM_PROFILE_FILE: &str = "LLVM_PROFILE_FILE";

pub trait Runtime: Send + Sync {
    fn info(&self) -> &RuntimeInfo;
    /// The process for `assign` in `worktree`, or for its bounded result
    /// resume when `resume_session` is set. The caller sets cwd, env and
    /// stdio.
    fn command(
        &self,
        assign: &Assign,
        attempt_dir: &Path,
        worktree: &Path,
        resume_session: Option<&str>,
    ) -> Command;
    /// Extra environment for the runtime, on top of the allowlist.
    fn env(&self) -> Vec<(&'static str, OsString)>;
}

/// The runtimes of the host by their names, as the daemon found them last.
#[derive(Default)]
pub struct Runtimes {
    found: Mutex<BTreeMap<String, Arc<dyn Runtime>>>,
    session: Notify,
}

impl From<BTreeMap<String, Arc<dyn Runtime>>> for Runtimes {
    fn from(found: BTreeMap<String, Arc<dyn Runtime>>) -> Self {
        Self {
            found: Mutex::new(found),
            session: Notify::new(),
        }
    }
}

impl Runtimes {
    fn found(&self) -> MutexGuard<'_, BTreeMap<String, Arc<dyn Runtime>>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The runtime `name`, when it can start a run.
    #[must_use]
    pub fn available(&self, name: &str) -> Option<Arc<dyn Runtime>> {
        let found = self.found().get(name).cloned();
        found.filter(|runtime| runtime.info().available)
    }

    #[must_use]
    pub fn infos(&self) -> Vec<RuntimeInfo> {
        self.found().values().map(|r| r.info().clone()).collect()
    }

    /// A session with the core has begun, so what is missing is looked for again.
    pub fn session_begins(&self) {
        self.session.notify_waiters();
    }

    /// Waits until it is time to look again for what is missing. A session that begins
    /// after this call counts, also before the wait: call it before the look.
    pub fn time_to_ask(&self, every: Duration) -> impl Future<Output = ()> {
        let session = self.session.notified();
        async move {
            tokio::time::timeout(every, session).await.ok();
        }
    }

    /// Looks for `claude` again until it is available: at each new session, and `every`
    /// so often. It can have been slow once, on a busy host, or come later. The next
    /// heartbeat tells the core.
    pub async fn keep_asking(&self, cfg: &RuntimeConfig, every: Duration) {
        let mut again = self.time_to_ask(every);
        while self.available(CLAUDE_CLI).is_none() {
            again.await;
            again = self.time_to_ask(every);
            let claude = ClaudeCli::detect(cfg, CLAUDE_WITHIN).await;
            if !self.infos().contains(claude.info()) {
                crate::log(&format!("runtime {CLAUDE_CLI}: {:?}", claude.info()));
                self.found().insert(CLAUDE_CLI.to_owned(), Arc::new(claude));
            }
        }
    }
}

pub struct ClaudeCli {
    bin: PathBuf,
    info: RuntimeInfo,
}

impl ClaudeCli {
    /// Resolves the binary once and asks it for its version (F5-J7: no auth
    /// probe). Unavailable when missing, older than 2.1.348, or silent for `limit`.
    pub async fn detect(cfg: &RuntimeConfig, limit: Duration) -> Self {
        let unavailable = |detail: String| RuntimeInfo {
            runtime: CLAUDE_CLI.to_owned(),
            slots: cfg.slots,
            probe_detail: detail,
            // `available` defaults to false.
            ..RuntimeInfo::default()
        };
        let bin = match resolve_claude(cfg.bin.as_deref(), limit).await {
            Ok(bin) => bin,
            Err(why) => {
                return Self {
                    bin: PathBuf::new(),
                    info: unavailable(why),
                };
            }
        };
        let asked = output_within(Command::new(&bin).arg("--version"), limit).await;
        let version = match asked {
            // Whatever answered here, the core gets its first words with each heartbeat.
            Ok(out) => {
                let said = String::from_utf8_lossy(&out.stdout);
                said.trim().chars().take(200).collect::<String>()
            }
            Err(why) => {
                let info = unavailable(format!("{} --version: {why:#}", bin.display()));
                return Self { bin, info };
            }
        };
        let info = match parse_version(&version) {
            Some(v) if v >= CLAUDE_MIN_VERSION => RuntimeInfo {
                runtime: CLAUDE_CLI.to_owned(),
                version: format!("{}.{}.{}", v.0, v.1, v.2),
                available: true,
                slots: cfg.slots,
                probe_detail: bin.display().to_string(),
            },
            Some(v) => RuntimeInfo {
                version: format!("{}.{}.{}", v.0, v.1, v.2),
                ..unavailable(format!("{} is older than 2.1.348", bin.display()))
            },
            None => unavailable(format!("{} --version answered {version:?}", bin.display())),
        };
        Self { bin, info }
    }
}

/// The instruction files `claude` would load from the directories above
/// `dir`, as `claudeMdExcludes` globs. `claude` reads `CLAUDE.md`,
/// `CLAUDE.local.md`, `.claude/CLAUDE.md`, `.claude/rules/` and `AGENTS.md`
/// of every ancestor but the root, whatever `--setting-sources` says, so a
/// worktree under the daemon user's home would read that user's
/// `~/.claude/CLAUDE.md` as a project file (J110).
#[must_use]
pub fn ancestor_memory_excludes(dir: &Path) -> Vec<String> {
    dir.ancestors()
        .skip(1)
        .filter(|a| a.parent().is_some())
        .flat_map(|a| MEMORY_FILES.map(|f| a.join(f).display().to_string()))
        .collect()
}

/// The instruction files `claude` reads.
const MEMORY_FILES: [&str; 6] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    ".claude/CLAUDE.md",
    ".claude/rules/**",
    "AGENTS.md",
    ".claude/AGENTS.md",
];

/// The instruction files at any depth under `dir`, as `claudeMdExcludes`
/// globs. `claude` loads the ones of a directory when it reads a file
/// there, and the run of a judged head reads files somebody else wrote.
fn nested_memory_excludes(dir: &Path) -> Vec<String> {
    MEMORY_FILES
        .map(|f| dir.join("**").join(f).display().to_string())
        .into()
}

/// The `env` block in the `--settings` of every `claude` the daemon starts:
/// no auto-memory. It stands there and not in the environment of the process,
/// because a value in `--settings` wins over the settings of the repo and over
/// an inherited variable (F5-J75).
#[must_use]
pub fn settings_env() -> serde_json::Value {
    serde_json::json!({"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"})
}

/// The `claude -p` argv of flow 5 §4.1, as corrected by the 2026-12-20 checks.
#[must_use]
pub fn claude_args(
    assign: &Assign,
    attempt_dir: &Path,
    worktree: &Path,
    resume_session: Option<&str>,
) -> Vec<String> {
    // A run that only reads loads no settings file at all: the project's
    // would be the checkout's, with its hooks, and its instruction files are
    // excluded at every depth.
    let only_reads = assign.worktree.as_ref().is_some_and(Worktree::only_reads);
    let mut excludes = ancestor_memory_excludes(worktree);
    let sources = if only_reads {
        excludes.extend(nested_memory_excludes(worktree));
        ""
    } else {
        "project,local"
    };
    let env = settings_env();
    let settings = if only_reads {
        // A second wall: `dontAsk` denies a read outside the directory too (F5-J131).
        let permissions = serde_json::json!({"blockReadsOutsideWorkingDirectories": true});
        serde_json::json!({"claudeMdExcludes": excludes, "env": env, "permissions": permissions})
    } else {
        serde_json::json!({"claudeMdExcludes": excludes, "env": env})
    };
    let limits = assign.limits.unwrap_or_default();
    let tools = assign.tools.clone().unwrap_or_default();
    let max_turns = match resume_session {
        Some(_) => RESUME_MAX_TURNS,
        None => limits.turn_ceiling,
    };
    let mut a: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        &assign.model,
        "--json-schema",
        &assign.result_schema_json,
        "--max-turns",
        &max_turns.to_string(),
        "--setting-sources",
        sources,
        "--settings",
        &settings.to_string(),
        "--mcp-config",
        &attempt_dir.join("mcp.json").to_string_lossy(),
        "--strict-mcp-config",
        "--permission-mode",
        "dontAsk",
        "--tools",
        &tools.tools.join(","),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if !tools.allow.is_empty() {
        a.extend(["--allowedTools".to_owned(), tools.allow.join(",")]);
    }
    if !tools.deny.is_empty() {
        a.extend(["--disallowedTools".to_owned(), tools.deny.join(",")]);
    }
    if let Some(session) = resume_session {
        a.extend(["--resume".to_owned(), session.to_owned()]);
    }
    a
}

impl Runtime for ClaudeCli {
    fn info(&self) -> &RuntimeInfo {
        &self.info
    }
    fn command(
        &self,
        assign: &Assign,
        attempt_dir: &Path,
        worktree: &Path,
        resume_session: Option<&str>,
    ) -> Command {
        let mut c = Command::new(&self.bin);
        c.args(claude_args(assign, attempt_dir, worktree, resume_session));
        c
    }
    fn env(&self) -> Vec<(&'static str, OsString)> {
        vec![("CLAUDE_CODE_RETRY_WATCHDOG", "1".into())]
    }
}

/// `fc-fake-runtime`: a scripted stand-in for `claude -p` (tests only).
pub struct Fake {
    bin: PathBuf,
    info: RuntimeInfo,
}

impl Fake {
    pub fn new(cfg: &RuntimeConfig) -> anyhow::Result<Self> {
        let bin = cfg.bin.clone().context("runtimes.fake needs `bin`")?;
        let available = bin.exists();
        Ok(Self {
            info: RuntimeInfo {
                runtime: "fake".to_owned(),
                version: "fake".to_owned(),
                available,
                slots: cfg.slots,
                probe_detail: bin.display().to_string(),
            },
            bin,
        })
    }
}

impl Runtime for Fake {
    fn info(&self) -> &RuntimeInfo {
        &self.info
    }
    fn command(
        &self,
        _assign: &Assign,
        attempt_dir: &Path,
        _worktree: &Path,
        resume_session: Option<&str>,
    ) -> Command {
        let mut c = Command::new(&self.bin);
        c.arg("--state-dir").arg(attempt_dir);
        if let Some(s) = resume_session {
            c.args(["--resume", s]);
        }
        c
    }
    /// A coverage build of the fake writes its counters where the daemon's
    /// go. Without the variable it writes `default.profraw` into its working
    /// directory, the worktree, which cleanup then keeps as a dirty tree.
    fn env(&self) -> Vec<(&'static str, OsString)> {
        std::env::var_os(LLVM_PROFILE_FILE)
            .map(|path| (LLVM_PROFILE_FILE, path))
            .into_iter()
            .collect()
    }
}

/// `claude --version` prints `2.1.353 (Claude Code)`.
#[must_use]
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s
        .split_whitespace()
        .next()?
        .split('.')
        .map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

/// The real `claude` binary: the configured path or the first on `PATH`,
/// with symlinks resolved and a mise shim replaced by `mise which claude`, which
/// may take `limit`.
///
/// # Errors
///
/// Why there is none, for the core.
pub async fn resolve_claude(configured: Option<&Path>, limit: Duration) -> Result<PathBuf, String> {
    let on_path = || {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|d| d.join("claude"))
            .find(|p| p.is_file())
    };
    let found = configured.map(Path::to_owned).or_else(on_path);
    let real = found.and_then(|found| Some((std::fs::canonicalize(&found).ok()?, found)));
    let (real, found) = real.ok_or("claude not found")?;
    let is_shim = real.file_name().is_some_and(|n| n == "mise")
        || found.components().any(|c| c.as_os_str() == "shims");
    if !is_shim {
        return Ok(real);
    }
    let out = output_within(Command::new("mise").args(["which", "claude"]), limit).await;
    let out = out.map_err(|why| format!("claude not found: mise which claude: {why:#}"))?;
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    std::fs::canonicalize(path).map_err(|_| "claude not found".to_owned())
}
