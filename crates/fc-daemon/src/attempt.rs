//! One attempt from `Assign` to its terminal `Result` or `Death` (flow 5
//! §2.3, §3.8, §4.1, §7.4): worktree, spawn in a new process group, stream
//! normalisation, kill with grace, bounded result resume, branch attestation.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fc_proto::hostlink::v1::{
    Accept, Assign, BranchAttestation, Cause, Death, DirectiveDelivered, Exit, Reject,
    Result as RunResultMsg, ResultResume, RuntimeEvent, Started, Totals, daemon_msg::Body,
    reject::Reason, runtime_event::Kind,
};
use fc_proto::judged;
use nix::fcntl::{FcntlArg, fcntl};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::{AccessFlags, Pid, access, getpgid};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader, ReadBuf};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::mpsc;

use crate::beside;
use crate::config::Config;
use crate::cred::Creds;
use crate::ledger::{AttemptKey, AttemptRecord, Ledger, Phase, Placed};
use crate::mcp::{self, Desk};
use crate::runtime::Runtime;
use crate::sample::Sampler;
use crate::spool::Outbox;
use crate::stream::{Out, StreamParser, Verdict, verdict};
use crate::{git, kill, link};

/// `RESULT_RESUME_MAX_TOKENS` when `Assign.limits` leaves it 0 (J58).
const DEFAULT_RESUME_MAX_TOKENS: u64 = 100_000;

/// The environment a runtime inherits from the daemon; everything else,
/// tokens included, is dropped (F5-J11).
const ENV_ALLOW: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "LANG",
    "LC_ALL",
    "TERM",
    "SHELL",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
];

/// The variable that marks every process of an attempt, so a restarted
/// daemon finds a runtime it spawned but never recorded.
pub const MARKER_VAR: &str = "FC_ATTEMPT";

/// How long a runtime whose result is in has to end on a SIGTERM.
const END_GRACE: Duration = Duration::from_secs(30);

pub enum Control {
    Kill { cause: Cause, grace: Duration },
    Directive(String),
}

/// What the core orders an attempt to do.
struct Controls {
    /// The directives that came before the runtime was there.
    early: VecDeque<String>,
    coming: mpsc::UnboundedReceiver<Control>,
}

impl Controls {
    /// The next order, the early ones first; `None` when no more can come.
    async fn recv(&mut self) -> Option<Control> {
        match self.early.pop_front() {
            Some(text) => Some(Control::Directive(text)),
            None => self.coming.recv().await,
        }
    }

    /// The cause and the grace of `control` when it is a kill. A directive
    /// is kept for the run.
    fn kill_or_keep(&mut self, control: Control) -> Option<(Cause, Duration)> {
        match control {
            Control::Kill { cause, grace } => Some((cause, grace)),
            Control::Directive(text) => {
                self.early.push_back(text);
                None
            }
        }
    }

    /// The first kill that comes. Never returns when none does.
    async fn killed(&mut self) -> (Cause, Duration) {
        while let Some(control) = self.coming.recv().await {
            if let Some(kill) = self.kill_or_keep(control) {
                return kill;
            }
        }
        std::future::pending().await
    }

    /// The first kill of those orders that have come.
    fn killed_by_now(&mut self) -> Option<(Cause, Duration)> {
        while let Ok(control) = self.coming.try_recv() {
            if let Some(kill) = self.kill_or_keep(control) {
                return Some(kill);
            }
        }
        None
    }

    /// Returns when the grace of the first kill that comes is over, and never
    /// when none comes.
    async fn end_of_grace(&mut self) {
        let (_, grace) = self.killed().await;
        tokio::time::sleep(grace).await;
    }
}

/// Reads the environment of process `pid`.
pub type Environ = Arc<dyn Fn(i32) -> std::io::Result<Vec<u8>> + Send + Sync>;

/// How the daemon reads the host's processes when it looks for a marker. A
/// test puts a read that hangs in its place.
pub struct Procs {
    /// `/proc/<pid>/environ`.
    pub environ: Environ,
    /// How long a kill waits for its walks.
    pub walk_limit: Duration,
}

impl Default for Procs {
    fn default() -> Self {
        Self {
            environ: Arc::new(|pid| std::fs::read(format!("/proc/{pid}/environ"))),
            walk_limit: MARKED_LIMIT,
        }
    }
}

/// What the attempt tasks share with the link.
pub struct Ctx {
    pub cfg: Config,
    pub procs: Procs,
    /// This binary, for the credential helper command.
    pub exe: PathBuf,
    pub outbox: Outbox,
    pub ledger: Ledger,
    pub creds: Arc<Creds>,
    pub briefs: Arc<Desk>,
    pub runtimes: BTreeMap<String, Arc<dyn Runtime>>,
    pub live: Mutex<HashMap<AttemptKey, mpsc::UnboundedSender<Control>>>,
    /// Held while an attempt ends: from its terminal message entering the
    /// spool until its record says `Ended`.
    pub ending: Mutex<()>,
}

impl Ctx {
    pub fn send(&self, body: Body) {
        if let Err(e) = self.outbox.send(body) {
            crate::log(&format!("spool write failed: {e}"));
        }
    }

    fn put(&self, rec: &AttemptRecord) {
        if let Err(e) = self.ledger.put(rec) {
            crate::log(&format!(
                "attempt record write failed for {:?}: {e}",
                rec.key
            ));
        }
    }

    /// Ends an attempt: spools its terminal message, then records it as
    /// `Ended`. The spool comes first, so a `Register` in between names the
    /// attempt running, finished or both (J106).
    ///
    /// A terminal message that is not in the spool never reaches the core.
    /// The record then stays live: the next `Register` names the attempt
    /// running, and the core ends it (§3.5).
    fn end(&self, rec: &mut AttemptRecord, terminal: Body) {
        let _ending = self.ending.lock().unwrap_or_else(PoisonError::into_inner);
        let ended_with_result = matches!(terminal, Body::Result(_));
        if let Err(e) = self.outbox.send(terminal) {
            crate::log(&format!(
                "the end of {:?} could not be spooled, so it stays live: {e}",
                rec.key
            ));
            return;
        }
        if ended_with_result && rec.is_judged() {
            kill::at(kill::REVIEW, "result-after-spool");
        }
        rec.phase = Phase::Ended {
            placed: rec.phase.placed().cloned(),
        };
        self.put(rec);
    }

    /// The records of one task. None of them is between its terminal
    /// message and its `Ended` record: the core may ask for a cleanup as
    /// soon as it has the message, and the attempt must not read as running
    /// then.
    pub fn task_records(&self, task_id: &str) -> std::io::Result<Vec<AttemptRecord>> {
        let _ending = self.ending.lock().unwrap_or_else(PoisonError::into_inner);
        let mut records = self.ledger.all()?;
        records.retain(|r| r.task_id == task_id);
        Ok(records)
    }

    /// The directory of every live attempt but `key`. An attempt has its
    /// directory from its `Assigned` record on, whose path is known before
    /// it is placed. As in `task_records`, no attempt that has sent its
    /// terminal message reads as live.
    fn used_beside(&self, key: &AttemptKey) -> std::io::Result<Vec<(AttemptKey, PathBuf)>> {
        let _ending = self.ending.lock().unwrap_or_else(PoisonError::into_inner);
        let others = self.ledger.all()?.into_iter();
        Ok(others
            .filter(|r| r.phase.is_live() && r.key != *key)
            .map(|r| {
                let path = git::worktree_path(&self.cfg, &r.task_id, r.key.attempt);
                (r.key, path)
            })
            .collect())
    }

    fn run_dir(&self, key: &AttemptKey) -> PathBuf {
        self.cfg
            .state_dir
            .join("runs")
            .join(format!("{}.a{}", key.job_id, key.attempt))
    }
}

/// The attempt's `--mcp-config`: the daemon-local server of §3.11, run as
/// `factory-daemon mcp` for this attempt.
pub fn mcp_config(ctx: &Ctx, key: &AttemptKey) -> serde_json::Value {
    serde_json::json!({"mcpServers": {mcp::SERVER: {
        "type": "stdio",
        "command": ctx.exe,
        "args": [
            "mcp",
            "--socket", ctx.cfg.mcp_socket(),
            "--job", key.job_id,
            "--attempt", key.attempt.to_string(),
        ],
    }}})
}

/// The value of the attempt's `FC_ATTEMPT`: its work root and its key. The
/// work root names the daemon, so a daemon's sweep never reaches the
/// processes of another daemon's attempt with the same key.
#[must_use]
pub fn marker(cfg: &Config, key: &AttemptKey) -> String {
    format!(
        "{}:{}/a{}",
        cfg.work_root.display(),
        key.job_id,
        key.attempt
    )
}

/// Drives an attempt whose `Assigned` record is already durable.
pub async fn run(ctx: Arc<Ctx>, assign: Assign, ctl: mpsc::UnboundedReceiver<Control>) {
    let mut ctl = Controls {
        early: VecDeque::new(),
        coming: ctl,
    };
    let wt = assign.worktree.clone().unwrap_or_default();
    let key = AttemptKey {
        job_id: assign.job_id.clone(),
        attempt: assign.attempt,
    };
    let mut rec = AttemptRecord {
        key: key.clone(),
        task_id: wt.task_id.clone(),
        repo: wt.repo.clone(),
        phase: Phase::Assigned,
    };
    let end = drive(&ctx, &assign, &mut rec, &mut ctl).await;
    match end {
        End::Rejected(reason, detail) => {
            crate::log(&format!(
                "attempt {} of {} is rejected, {}: {detail}",
                key.attempt,
                key.job_id,
                reason.as_str_name()
            ));
            rec.phase = Phase::Rejected {
                reason: reason as i32,
                detail: detail.clone(),
            };
            ctx.put(&rec);
            ctx.send(Body::Reject(Reject {
                job_id: key.job_id.clone(),
                attempt: key.attempt,
                reason: reason as i32,
                detail,
            }));
        }
        End::Terminal(body) => ctx.end(&mut rec, *body),
    }
    ctx.creds.forget(&key);
    ctx.live
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&key);
}

enum End {
    Rejected(Reason, String),
    Terminal(Box<Body>),
}

#[expect(
    clippy::too_many_lines,
    reason = "one attempt's whole protocol in order: place, accept, run, resume, verdict"
)]
async fn drive(ctx: &Ctx, assign: &Assign, rec: &mut AttemptRecord, ctl: &mut Controls) -> End {
    let key = rec.key.clone();
    let Some(rt) = ctx
        .runtimes
        .get(&assign.runtime)
        .filter(|r| r.info().available)
        .cloned()
    else {
        return End::Rejected(
            Reason::RuntimeUnavailable,
            format!("runtime `{}` is not available", assign.runtime),
        );
    };
    let death =
        |cause: Cause, exit: Option<Exit>, p: Option<&StreamParser>, errors: Vec<String>| {
            Body::Death(Death {
                job_id: key.job_id.clone(),
                attempt: key.attempt,
                cause: cause as i32,
                exit,
                limit_reset_at: if cause == Cause::Usage {
                    p.and_then(|p| p.limit.as_ref()).and_then(|l| l.reset_at)
                } else {
                    None
                },
                schema_errors_json: if errors.is_empty() {
                    String::new()
                } else {
                    serde_json::to_string(&errors).unwrap_or_default()
                },
                ..Death::default()
            })
        };
    tokio::select! {
        // First, so that a kill during a placement always waits for its end.
        biased;
        () = link::earlier_attempts_end(ctx, rec) => {}
        (cause, _) = ctl.killed() => {
            return End::Terminal(Box::new(death(cause, None, None, Vec::new())));
        }
    }
    let helper = git::helper_command(&ctx.exe, &ctx.cfg.cred_socket(), &key);
    let wt = assign.worktree.clone().unwrap_or_default();
    let in_use = || ctx.used_beside(&key);
    let placed = match git::prepare(&ctx.cfg, &helper, &key, &wt, in_use).await {
        Ok(p) => p,
        Err(e) => return End::Rejected(Reason::WorktreeFailed, format!("{e:#}")),
    };
    // `prepare` wrote the files of a run that only reads beside its checkout.
    if !wt.only_reads()
        && let Err(e) = beside::write(&placed.worktree, &wt.files)
    {
        // The core learns a path from `Started` only, so nothing else would
        // ever remove this worktree.
        git::remove(&ctx.cfg, &wt.repo, &placed.worktree, &placed.branch)
            .await
            .ok();
        return End::Rejected(Reason::WorktreeFailed, format!("{e:#}"));
    }
    kill::at(&assign.kind, "placed-before-accept");
    rec.phase = Phase::Accepted {
        placed: placed.clone(),
    };
    ctx.put(rec);
    ctx.send(Body::Accept(Accept {
        job_id: key.job_id.clone(),
        attempt: key.attempt,
    }));
    kill::at(&assign.kind, "accept-before-spawn");

    if let Some((cause, _)) = ctl.killed_by_now() {
        return End::Terminal(Box::new(death(cause, None, None, Vec::new())));
    }

    let dir = ctx.run_dir(&key);
    // A run that only reads has no brief, so it gets no MCP server.
    let servers = if wt.only_reads() {
        serde_json::json!({"mcpServers": {}})
    } else {
        mcp_config(ctx, &key)
    };
    if let Err(e) = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("mcp.json"), servers.to_string()))
    {
        return End::Terminal(Box::new(death(
            Cause::Unknown,
            None,
            None,
            vec![format!("attempt dir: {e}")],
        )));
    }
    let mut sampler = Sampler::default();
    let run = Run {
        ctx,
        rt: rt.as_ref(),
        assign,
        placed: &placed,
        dir: &dir,
        key: &key,
    };

    let first = match run
        .once(
            None,
            &assign.rendered_prompt,
            StreamParser::default(),
            ctl,
            &mut sampler,
            Some(rec),
        )
        .await
    {
        Ok(end) => end,
        Err(e) => {
            return End::Terminal(Box::new(death(
                Cause::Unknown,
                None,
                None,
                vec![format!("spawn: {e}")],
            )));
        }
    };
    let max_tokens = match assign.limits.unwrap_or_default().result_resume_max_tokens {
        0 => DEFAULT_RESUME_MAX_TOKENS,
        n => n,
    };
    let mut totals = first.totals();
    let (mut last, mut resumed) = (first, false);
    let mut v = verdict(&last.parser, last.ordered, None, max_tokens);
    if let Verdict::Resume {
        errors,
        context_tokens,
    } = &v
    {
        ctx.send(Body::RuntimeEvent(RuntimeEvent {
            job_id: key.job_id.clone(),
            attempt: key.attempt,
            job_seq: last.parser_line(),
            kind: Some(Kind::ResultResume(ResultResume {
                errors: errors.clone(),
                context_tokens: *context_tokens,
            })),
        }));
        let prompt = resume_prompt(wt.only_reads().then_some(placed.worktree.as_path()), errors);
        if let Some(walks) = &last.late {
            walks.stop();
        }
        let session = last.parser.session_ref.clone().unwrap_or_default();
        let parser = StreamParser::continuing(&last.parser);
        match run
            .once(Some(&session), &prompt, parser, ctl, &mut sampler, None)
            .await
        {
            Ok(second) => {
                add_totals(&mut totals, &second.totals());
                v = verdict(&second.parser, second.ordered, Some(errors), max_tokens);
                last = second;
                resumed = true;
            }
            Err(e) => {
                // Walks that were stopped for this resume have no walks of
                // its end after them. These take their place.
                kill_marked(&ctx.procs, marker(&ctx.cfg, &key)).await;
                v = Verdict::Death {
                    cause: Cause::InvalidResult,
                    limit_reset_at: None,
                    errors: vec![format!("resume spawn: {e}")],
                }
            }
        }
    }
    let (cause, errors) = match v {
        Verdict::Valid { payload } => {
            let attested = attest(ctx, assign, &placed, &key, ctl).await;
            return End::Terminal(Box::new(Body::Result(RunResultMsg {
                job_id: key.job_id.clone(),
                attempt: key.attempt,
                payload_json: serde_json::to_vec(&payload).unwrap_or_default(),
                exit: Some(last.exit.clone()),
                totals: Some(totals),
                branch: attested,
                result_resumed: resumed,
                raw_tail_ref: String::new(),
            })));
        }
        Verdict::Death { cause, errors, .. } => (cause, errors),
        // `verdict` never asks to resume the resume run.
        Verdict::Resume { errors, .. } => (Cause::InvalidResult, errors),
    };
    End::Terminal(Box::new(death(
        cause,
        Some(last.exit.clone()),
        Some(&last.parser),
        errors,
    )))
}

/// §3.7: the remote head of the attempt's branch. A run that only reads has
/// no branch, so nothing is attested for it.
///
/// The run is over and its result is valid, so a kill that comes now changes
/// neither. It gives the read its grace, and the result then goes to the core
/// with the head that was read, or with none (F5-J80). Only a read that worked
/// says that the branch is absent (F5-J83).
async fn attest(
    ctx: &Ctx,
    assign: &Assign,
    placed: &Placed,
    key: &AttemptKey,
    ctl: &mut Controls,
) -> Option<BranchAttestation> {
    if placed.branch.is_empty() {
        return None;
    }
    let read = tokio::select! {
        read = git::remote_head(&ctx.cfg, key, placed) => read,
        () = ctl.end_of_grace() => Err(anyhow::anyhow!("stopped at the end of a kill's grace")),
    };
    let absent = read.as_ref().is_ok_and(String::is_empty);
    let remote_head_sha = read.unwrap_or_else(|e| {
        crate::log(&format!("{key:?} is reported without a remote head: {e:#}"));
        String::new()
    });
    Some(BranchAttestation {
        repo: assign
            .worktree
            .as_ref()
            .map(|w| w.repo.clone())
            .unwrap_or_default(),
        branch: placed.branch.clone(),
        remote_head_sha,
        read_at: Some(SystemTime::now().into()),
        absent,
    })
}

struct RunEnd {
    parser: StreamParser,
    exit: Exit,
    ordered: Option<Cause>,
    /// The walks for the run's marker, if they outlived the wait for them.
    late: Option<LateWalks>,
}

impl RunEnd {
    fn totals(&self) -> Totals {
        self.parser
            .result
            .as_ref()
            .map(|r| r.totals)
            .unwrap_or_default()
    }
    fn parser_line(&self) -> u64 {
        self.parser.next_line()
    }
}

fn add_totals(t: &mut Totals, o: &Totals) {
    t.turns += o.turns;
    t.input_tokens += o.input_tokens;
    t.output_tokens += o.output_tokens;
    t.cache_read_tokens += o.cache_read_tokens;
    t.cache_write_tokens += o.cache_write_tokens;
    t.cost_usd_estimate += o.cost_usd_estimate;
}

struct Run<'a> {
    ctx: &'a Ctx,
    rt: &'a dyn Runtime,
    assign: &'a Assign,
    placed: &'a Placed,
    dir: &'a Path,
    key: &'a AttemptKey,
}

impl Run<'_> {
    /// Spawns one process (the run, or its resume), feeds it `prompt`, and
    /// normalises its stream until it exits. Its exit ends the stream, with
    /// what the pipe holds then (F5-J37). `started` is the record to move to
    /// `Started` (first run only).
    async fn once(
        &self,
        resume: Option<&str>,
        prompt: &str,
        mut parser: StreamParser,
        ctl: &mut Controls,
        sampler: &mut Sampler,
        started: Option<&mut AttemptRecord>,
    ) -> std::io::Result<RunEnd> {
        let mut child = self.spawn(resume)?;
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .unwrap_or_default();
        let group = Pid::from_raw(pid);
        sampler.begin(std::time::Instant::now());
        let every = Duration::from_millis(self.ctx.cfg.resource_sample_ms.max(100));
        let mut sample_tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        if let Some(rec) = started {
            self.mark_started(rec, pid);
        }
        let pipe = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("the runtime's stdin is not piped"))?;
        let mut stdin = Some(Stdin::new(pipe, prompt));
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("the runtime's stdout is not piped"))?;
        let mut stdout = BufReader::new(Stdout {
            pipe: stdout,
            tail: None,
        });
        let mut partial = Vec::new();
        let mut stdout_open = true;
        let mut killed = false;
        let mut ordered: Option<Cause> = None;
        let mut sigkill_at: Option<tokio::time::Instant> = None;
        let mut ctl_open = true;
        let status: ExitStatus = loop {
            tokio::select! {
                line = next_line(&mut stdout, &mut partial), if stdout_open => match line {
                    Some(l) => {
                        self.feed(&mut parser, &l);
                        // With stdin open, `claude -p` never exits after its
                        // result (fixtures fx3, fx3b).
                        let closed = stdin.take_if(|_| parser.result.is_some());
                        // The runtime may hold the directive unread, and the
                        // close does not take it back: it would start a new
                        // turn, with a turn count of its own.
                        if closed.is_some_and(|stdin| stdin.told) && !killed {
                            parser.closed = true;
                            signal_group(group, Signal::SIGTERM);
                            sigkill_at = Some(tokio::time::Instant::now() + END_GRACE);
                        }
                    }
                    // The stream is over. The process may run on, and a kill
                    // still reaches it.
                    None => stdout_open = false,
                },
                status = child.wait() => break status?,
                c = ctl.recv(), if ctl_open => match c {
                    Some(Control::Kill { cause, grace }) if !killed => {
                        killed = true;
                        // A kill ends the run and not a valid result that is in.
                        ordered = (!parser.has_valid_output()).then_some(cause);
                        signal_group(group, Signal::SIGTERM);
                        sigkill_at = Some(tokio::time::Instant::now() + grace);
                    }
                    // The resume is asked for the result alone (§8.2).
                    Some(Control::Directive(text)) if resume.is_none() => {
                        if let Some(stdin) = stdin.as_mut() {
                            stdin.tell(&text);
                        }
                    }
                    Some(Control::Kill { .. } | Control::Directive(_)) => {}
                    None => ctl_open = false,
                },
                line = write_line(&mut stdin) => if line.directive {
                    self.emit(Out::Event { job_seq: parser.next_line(), kind: Kind::DirectiveDelivered(DirectiveDelivered { channel: "stdin".to_owned() }) });
                },
                () = sleep_until(sigkill_at), if sigkill_at.is_some() => {
                    signal_group(group, Signal::SIGKILL);
                    sigkill_at = None;
                }
                _ = sample_tick.tick() => {
                    if let Some(mut sample) = sampler.sample(pid, &self.placed.worktree) {
                        sample.job_id.clone_from(&self.key.job_id);
                        sample.attempt = self.key.attempt;
                        self.ctx.send(Body::ResourceSample(sample));
                    }
                }
            }
        };
        // What the runtime started ended before this exit (`reaper`), unless
        // that was killed. Then its group and its marker still find the most.
        signal_group(group, Signal::SIGKILL);
        stdout.get_mut().end();
        let late = kill_marked(&self.ctx.procs, marker(&self.ctx.cfg, self.key)).await;
        while let Some(l) = next_line(&mut stdout, &mut partial).await {
            self.feed(&mut parser, &l);
        }
        let exit = Exit {
            code: status.code(),
            signal: std::os::unix::process::ExitStatusExt::signal(&status),
            runtime_subtype: parser
                .result
                .as_ref()
                .map(|r| r.subtype.clone())
                .unwrap_or_default(),
        };
        Ok(RunEnd {
            parser,
            exit,
            ordered,
            late,
        })
    }

    /// Spawns the runtime in the worktree, in its own process group, with
    /// only the allowed environment and the attempt's marker. The child is this
    /// daemon's `exec` (`reaper`), which ends as the runtime does. Its pid is
    /// the id of the runtime's group.
    fn spawn(&self, resume: Option<&str>) -> std::io::Result<tokio::process::Child> {
        let stderr = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("stderr.log"))?;
        let runtime = self
            .rt
            .command(self.assign, self.dir, &self.placed.worktree, resume);
        let program = runtime.as_std().get_program();
        // A program that is not there fails the spawn, and not the `exec`.
        if Path::new(program).is_absolute() {
            access(program, AccessFlags::X_OK)?;
        }
        let mut cmd = tokio::process::Command::new(&self.ctx.exe);
        cmd.arg("exec")
            .arg(marker(&self.ctx.cfg, self.key))
            .arg(program)
            .args(runtime.as_std().get_args());
        cmd.current_dir(&self.placed.worktree)
            .process_group(0)
            .env_clear()
            .envs(
                ENV_ALLOW
                    .iter()
                    .filter_map(|k| std::env::var_os(k).map(|v| (*k, v))),
            )
            .envs(self.rt.env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr);
        cmd.spawn()
    }

    /// Moves `rec` to `Started` and reports it.
    fn mark_started(&self, rec: &mut AttemptRecord, pid: i32) {
        rec.phase = Phase::Started {
            placed: self.placed.clone(),
            pgid: pid,
            pid,
            started_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
        };
        self.ctx.put(rec);
        self.ctx.send(Body::Started(Started {
            job_id: self.key.job_id.clone(),
            attempt: self.key.attempt,
            pgid: pid,
            pid,
            worktree_path: self.placed.worktree.display().to_string(),
            branch: self.placed.branch.clone(),
            base_sha: self.placed.base_sha.clone(),
        }));
    }

    /// A line that is not UTF-8 is not JSON, and is fed as such a line.
    fn feed(&self, parser: &mut StreamParser, line: &[u8]) {
        let line = std::str::from_utf8(line).unwrap_or_default();
        for out in parser.feed(line, SystemTime::now()) {
            self.emit(out);
        }
    }

    fn emit(&self, out: Out) {
        let is_turn = matches!(
            out,
            Out::Event {
                kind: Kind::Turn(_),
                ..
            }
        );
        let body = match out {
            Out::Event { job_seq, kind } => Body::RuntimeEvent(RuntimeEvent {
                job_id: self.key.job_id.clone(),
                attempt: self.key.attempt,
                job_seq,
                kind: Some(kind),
            }),
            Out::Usage(mut s) => {
                s.job_id.clone_from(&self.key.job_id);
                s.attempt = self.key.attempt;
                Body::UsageSample(s)
            }
        };
        self.ctx.send(body);
        if is_turn {
            kill::at(&self.assign.kind, "turn-after-spool");
        }
    }
}

/// The line that asks a run for its result once more, with what was wrong
/// with the last one. The errors quote what the run returned. A run that
/// only reads gets them as a file in `read_dir`, its own, that the line names:
/// the CLI reads the file that an `@path` in a prompt names, without a tool
/// call and past the run's read boundary. A worker has a shell, so its
/// prompt is no boundary and holds the errors.
fn resume_prompt(read_dir: Option<&Path>, errors: &[String]) -> String {
    let Some(dir) = read_dir else {
        return format!("submit your result: {}", errors.join("; "));
    };
    // Best effort: without the file the run still learns that its result
    // was not valid, and the schema is in its session.
    std::fs::write(
        dir.join(judged::LAST_FAILURE),
        format!("{}\n", errors.join("\n")),
    )
    .ok();
    format!(
        "submit your result: the file `{}` says what was wrong with the last one",
        judged::LAST_FAILURE
    )
}

/// The runtime's stdout, which ends with the runtime's exit (F5-J37).
///
/// A process that is not below the runtime can hold the pipe open for as long
/// as it lives, and no kill of the daemon's reaches it. So the end of the file
/// is not waited for once the runtime has exited.
struct Stdout {
    pipe: ChildStdout,
    /// After the runtime's exit: what the pipe held then.
    tail: Option<Cursor<Vec<u8>>>,
}

impl Stdout {
    /// The runtime has exited. Takes what the pipe holds now, which is all
    /// the runtime wrote and nobody read yet; nothing after it is read.
    fn end(&mut self) {
        let capacity = fcntl(&self.pipe, FcntlArg::F_GETPIPE_SZ)
            .ok()
            .and_then(|bytes| usize::try_from(bytes).ok())
            .unwrap_or_default();
        let mut tail = vec![0; capacity];
        // One read takes all of it: a pipe holds no more than its capacity.
        // The read never waits: tokio made the pipe non-blocking, and an
        // empty pipe that someone still holds is an error here.
        let held = nix::unistd::read(&self.pipe, &mut tail).unwrap_or_default();
        tail.truncate(held);
        self.tail = Some(Cursor::new(tail));
    }
}

impl AsyncRead for Stdout {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        match &mut this.tail {
            None => Pin::new(&mut this.pipe).poll_read(cx, buf),
            Some(tail) => Pin::new(tail).poll_read(cx, buf),
        }
    }
}

/// The next line of `stdout`, with its newline if it has one; `None` once the
/// stream is over or cannot be read.
///
/// A select branch: dropped part-way, the next call goes on with what
/// `partial` holds of the line.
async fn next_line(stdout: &mut BufReader<Stdout>, partial: &mut Vec<u8>) -> Option<Vec<u8>> {
    stdout.read_until(b'\n', partial).await.ok()?;
    (!partial.is_empty()).then(|| std::mem::take(partial))
}

/// The runtime's stdin and the lines that wait for it: the prompt, then the
/// directive.
struct Stdin {
    pipe: ChildStdin,
    lines: VecDeque<Line>,
    told: bool,
}

impl Stdin {
    fn new(pipe: ChildStdin, prompt: &str) -> Self {
        Self {
            pipe,
            lines: VecDeque::from([Line::new(prompt, false)]),
            told: false,
        }
    }

    /// A run gets one directive, also when the core sends it again (§8.2).
    fn tell(&mut self, directive: &str) {
        if !self.told {
            self.told = true;
            self.lines.push_back(Line::new(directive, true));
        }
    }
}

struct Line {
    /// What the pipe has not taken yet.
    rest: Cursor<Vec<u8>>,
    directive: bool,
}

impl Line {
    fn new(content: &str, directive: bool) -> Self {
        Self {
            rest: Cursor::new(user_line(content).into_bytes()),
            directive,
        }
    }
}

/// Writes the first waiting line and returns it. With no line to write, or
/// no stdin to write it to, it never returns.
///
/// A select branch: the pipe takes only what the runtime reads, and the
/// attempt's loop must not wait for a runtime that does not read. Dropped
/// part-way, the next call goes on where the line's cursor stands
/// (`write_all_buf` advances it by what the pipe took).
async fn write_line(stdin: &mut Option<Stdin>) -> Line {
    if let Some(Stdin { pipe, lines, .. }) = stdin
        && let Some(line) = lines.front_mut()
    {
        if pipe.write_all_buf(&mut line.rest).await.is_ok()
            && let Some(line) = lines.pop_front()
        {
            return line;
        }
        // A runtime that closed its stdin shows that in its exit.
        *stdin = None;
    }
    std::future::pending().await
}

/// Signals a process group that may have exited already; a gone group needs
/// no signal.
fn signal_group(group: Pid, signal: Signal) {
    killpg(group, signal).ok();
}

/// Sleeps until `at`. Only the select branch that `sigkill_at.is_some()`
/// enables polls it, so `None` is never awaited.
async fn sleep_until(at: Option<tokio::time::Instant>) {
    tokio::time::sleep_until(at.unwrap_or_else(tokio::time::Instant::now)).await;
}

/// One stream-json user message (§4.1, corrected 2026-12-20).
#[must_use]
pub fn user_line(content: &str) -> String {
    let v = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "parent_tool_use_id": null,
    });
    format!("{v}\n")
}

/// Kills what is left of an attempt this daemon no longer supervises (a
/// record from before a restart): its process group with grace, then every
/// process carrying its marker. Reports the death and ends the record.
///
/// The record's pgid is from before the restart, and maybe from before a
/// reboot. The kernel may have given the number to a process group of the
/// user's that has nothing to do with the attempt. So the group is signalled
/// only while one of its members carries the attempt's marker. A look that is
/// held up is no answer, and the group gets no signal on it. During the
/// grace the group counts as still there, so the grace runs to its end.
///
/// Nothing of the attempt starts again, so the walks after the group go on
/// when they outlive the wait for them, and kill what they find. Only they
/// reach the git processes of a judged head that outlived their daemon.
pub async fn kill_orphan(ctx: &Ctx, mut rec: AttemptRecord, cause: Cause, grace: Duration) {
    let marker = marker(&ctx.cfg, &rec.key);
    if let Phase::Started { pgid, .. } = rec.phase {
        let pg = Pid::from_raw(pgid);
        if matches!(look_at_group(&ctx.procs, &marker, pg).await, Group::Marked) {
            signal_group(pg, Signal::SIGTERM);
            let deadline = tokio::time::Instant::now() + grace;
            while !matches!(
                look_at_group(&ctx.procs, &marker, pg).await,
                Group::Unmarked
            ) && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if matches!(look_at_group(&ctx.procs, &marker, pg).await, Group::Marked) {
                signal_group(pg, Signal::SIGKILL);
            }
        }
    }
    kill_marked(&ctx.procs, marker).await;
    let death = Body::Death(Death {
        job_id: rec.key.job_id.clone(),
        attempt: rec.key.attempt,
        cause: cause as i32,
        ..Death::default()
    });
    ctx.end(&mut rec, death);
}

/// What a look at a process group found.
enum Group {
    /// A process in it carries the marker.
    Marked,
    /// None does, or the group is gone.
    Unmarked,
    /// The look outlived its limit.
    HeldUp,
}

/// Whether a process that carries `marker` is in group `pg`. The look reads
/// `/proc` as a walk does, so it is off the async threads and has the walk's
/// limit.
async fn look_at_group(procs: &Procs, marker: &str, pg: Pid) -> Group {
    let look = tokio::task::spawn_blocking({
        let (environ, marker) = (procs.environ.clone(), marker.to_owned());
        move || marked(&environ, &marker).any(|pid| getpgid(Some(pid)) == Ok(pg))
    });
    match tokio::time::timeout(procs.walk_limit, look).await {
        Ok(Ok(true)) => Group::Marked,
        // A look that died read nothing, and names no group the attempt's.
        Ok(Ok(false) | Err(_)) => Group::Unmarked,
        Err(_) => {
            crate::log(&format!(
                "the look for a process with {MARKER_VAR}={marker} in group {pg} is held up \
                 after {:?}: the daemon signals the group only on an answer",
                procs.walk_limit
            ));
            Group::HeldUp
        }
    }
}

/// SIGKILLs every process that carries `marker`. The kernel lists `/proc`
/// before the first kill lands, so a walk misses a child forked during it.
/// The walks after it find that child, whose parent is dead by then.
///
/// A walk reads the environment of every process of the host: 4 ms with 130
/// processes and 125 ms with 2,100 (measured, 2026-12-22). So it runs off the
/// async threads. Such a read can block on a process that is stuck in the
/// kernel, and the end of a run must not wait for that. The walks then go on
/// in their thread, and kill what they find when the read comes free. The
/// caller gets them, to stop them before a process starts that carries the
/// marker and has to live.
async fn kill_marked(procs: &Procs, marker: String) -> Option<LateWalks> {
    let may_kill = Arc::new(Mutex::new(true));
    let reading = Arc::new(AtomicI32::new(0));
    let walks = tokio::task::spawn_blocking({
        let (may_kill, marker) = (may_kill.clone(), marker.clone());
        let (environ, reading) = (procs.environ.clone(), reading.clone());
        let environ: Environ = Arc::new(move |pid| {
            reading.store(pid, Ordering::Relaxed);
            environ(pid)
        });
        move || {
            for _ in 0..MARKED_WALKS {
                for pid in marked(&environ, &marker) {
                    let may_kill = may_kill.lock().unwrap_or_else(PoisonError::into_inner);
                    if *may_kill {
                        // The process may have exited since /proc was read.
                        // Its pid may name another process by now, and the
                        // kill then hits that one: nothing ties the read to
                        // the kill.
                        nix::sys::signal::kill(pid, Signal::SIGKILL).ok();
                    }
                }
            }
        }
    });
    if tokio::time::timeout(procs.walk_limit, walks).await.is_ok() {
        return None;
    }
    crate::log(&format!(
        "the look for the processes with {MARKER_VAR}={marker} is held up after {:?}, in the \
         read of process {}. It goes on and kills what it finds. Until then such a process \
         lives on, and for good when this daemon ends first: the attempt's record is ended, \
         so nothing looks for it again",
        procs.walk_limit,
        reading.load(Ordering::Relaxed)
    ));
    Some(LateWalks { marker, may_kill })
}

/// Walks that were still going on when their kill stopped waiting for them.
struct LateWalks {
    marker: String,
    /// The walks hold this over each kill. So once it says no, no kill of
    /// theirs lands any more, not even one they had already decided on.
    may_kill: Arc<Mutex<bool>>,
}

impl LateWalks {
    /// The walks kill nothing more. The result resume of a run carries the
    /// marker of the run, and a kill that lands after the resume began would
    /// end the attempt as a death that counts (issue 35). The walks at the
    /// end of the resume find what these had not reached.
    fn stop(&self) {
        *self.may_kill.lock().unwrap_or_else(PoisonError::into_inner) = false;
        crate::log(&format!(
            "the look for the processes with {MARKER_VAR}={} kills nothing more: the result \
             resume starts, and the look at its end follows",
            self.marker
        ));
    }
}

const MARKED_WALKS: usize = 3;
const MARKED_LIMIT: Duration = Duration::from_secs(10);

/// Every process whose environment carries `FC_ATTEMPT=<marker>`, by rising
/// pid, each read when the iterator comes to it.
fn marked(environ: &Environ, marker: &str) -> impl Iterator<Item = Pid> {
    let needle = format!("{MARKER_VAR}={marker}");
    let environ = environ.clone();
    let carries = move |pid: &i32| {
        environ(*pid).is_ok_and(|env| env.split(|b| *b == 0).any(|kv| kv == needle.as_bytes()))
    };
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(carries)
        .map(Pid::from_raw)
}
