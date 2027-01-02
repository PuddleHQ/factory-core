//! Register, the `Link` stream and the core's commands (flow 5 §3.2–§3.5):
//! reconnect with backoff, spool replay, commands applied in `cmd_seq`
//! order, dispositions, heartbeats.

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, bail};
use fc_proto::hostlink::v1::{
    Accept, Assign, Cause, CleanupDone, CmdAck, CoreMsg, Heartbeat, HostProperties, KeptPath,
    RegisterReply, RegisterRequest, Reject, RunningAttempt, Started, core_msg, daemon_msg::Body,
    disposition::Action, host_link_client::HostLinkClient, reject::Reason,
};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::metadata::MetadataValue;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};

use crate::attempt::{self, Control, Ctx, Procs};
use crate::config::Config;
use crate::cred::Creds;
use crate::ledger::{AttemptKey, AttemptRecord, Ledger, Phase};
use crate::runtime::{ASK_AGAIN, CLAUDE_WITHIN, ClaudeCli, Fake, Runtime};
use crate::spool::{Outbox, Spool};
use crate::stream::cause_of_kill_reason;
use crate::{beside, git, host, kill, probe, wire};

pub const PROTOCOL_MAJOR: u32 = 1;
/// 1: a judged head and its base come from the remote and not from the
/// mirror (F5-J39).
/// 2: the last verdict and the task are written beside the head (F5-J44).
/// 3: the head of a branch is placed for a run that reads it (F5-J111).
/// 4: files are written beside a worktree too (F5-J122).
pub const PROTOCOL_MINOR: u32 = 4;
/// `Kill.grace_s` when the core leaves it 0, and the grace of a disposition
/// KILL, which carries none (F5-J14).
const DEFAULT_GRACE: Duration = Duration::from_secs(30);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// How long the core may say nothing. It acks each heartbeat, so a silent one
/// stands still or the connection is lost. This is the core's `knobs::HOST_LOST`,
/// which a test ties to it: by then the core has given up the runs of this host,
/// and a new `Register` ends none that it still wants (F5-J160).
pub const CORE_SILENT: Duration = Duration::from_mins(10);

/// What the core says to `call`, or an error after `CORE_SILENT`.
async fn heard<T>(
    call: &str,
    answer: impl Future<Output = Result<T, tonic::Status>>,
) -> anyhow::Result<T> {
    match tokio::time::timeout(CORE_SILENT, answer).await {
        Ok(answer) => Ok(answer?),
        Err(_) => bail!("the core said nothing for {CORE_SILENT:?}, at {call}"),
    }
}

pub struct Daemon {
    ctx: Arc<Ctx>,
    boot_id: String,
    token: String,
    last_cmd_seq: AtomicU64,
    probe_started: AtomicBool,
    tmux: Arc<probe::Tmux>,
}

/// Runs the daemon until SIGTERM or SIGINT, and ends its usage probe then
/// (F5-J77). The runtimes run on: the next start reports them, and the core
/// has them killed (§3.5).
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    kill::check_env()?;
    for dir in [&cfg.state_dir, &cfg.work_root, &cfg.mirror_root] {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    // A mirror has all of a private repo, and a config that git and the runs write to.
    for dir in [&cfg.state_dir, &cfg.mirror_root] {
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .with_context(|| format!("setting the mode of {} to 0700", dir.display()))?;
    }
    let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned();
    let outbox = Outbox::new(Spool::open(&cfg.state_dir.join("spool"), &boot_id)?);
    let ledger = Ledger::open(&cfg.state_dir)?;
    let creds = Creds::new(outbox.clone());
    let briefs = Arc::new(crate::mcp::Desk::new(outbox.clone(), &boot_id));
    let mut runtimes: BTreeMap<String, Arc<dyn Runtime>> = BTreeMap::new();
    for (name, rc) in cfg.runtimes.iter().filter(|(_, rc)| rc.enabled) {
        let rt: Arc<dyn Runtime> = match name.as_str() {
            "claude-cli" => Arc::new(ClaudeCli::detect(rc, CLAUDE_WITHIN).await),
            _ => Arc::new(Fake::new(rc)?),
        };
        crate::log(&format!("runtime {name}: {:?}", rt.info()));
        runtimes.insert(name.clone(), rt);
    }
    let daemon = Arc::new(Daemon {
        token: cfg.host_token()?,
        last_cmd_seq: AtomicU64::new(ledger.last_cmd_seq()?),
        tmux: Arc::new(probe::Tmux::new(cfg.tmux_socket())),
        ctx: Arc::new(Ctx {
            exe: std::env::current_exe()?,
            cfg,
            outbox: outbox.clone(),
            ledger,
            creds: creds.clone(),
            briefs: briefs.clone(),
            runtimes: runtimes.into(),
            live: Mutex::default(),
            ending: Mutex::default(),
            procs: Procs::default(),
        }),
        boot_id,
        probe_started: AtomicBool::new(false),
    });
    crate::log(&format!("boot {}", daemon.boot_id));

    let socket = daemon.ctx.cfg.cred_socket();
    let serving = creds.clone();
    tokio::spawn(async move {
        if let Err(e) = serving.serve(&socket).await {
            crate::log(&format!("credential socket: {e}"));
        }
    });
    tokio::spawn(creds.watch_expiry());
    let (socket, ctx) = (daemon.ctx.cfg.mcp_socket(), daemon.ctx.clone());
    tokio::spawn(async move {
        let live = move |key: &AttemptKey| {
            ctx.live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(key)
        };
        if let Err(e) = briefs.serve(&socket, live).await {
            crate::log(&format!("mcp socket: {e}"));
        }
    });
    let ctx = daemon.ctx.clone();
    tokio::spawn(async move {
        let claude = ctx.cfg.runtimes.get("claude-cli").filter(|rc| rc.enabled);
        if let Some(claude) = claude {
            ctx.runtimes.keep_asking(claude, ASK_AGAIN).await;
        }
    });
    let flushing = outbox.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let flushed = flushing.spool().flush();
            if let Err(e) = flushed {
                crate::log(&format!("spool flush: {e}"));
            }
        }
    });

    // Until here a signal ends the process by itself: the start can hang, and
    // no probe runs before the link.
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let signal = tokio::select! {
        never = daemon.clone().stay_linked() => match never {},
        _ = term.recv() => "SIGTERM",
        _ = int.recv() => "SIGINT",
    };
    crate::log(&format!("{signal}: stopping"));
    daemon.tmux.end().await;
    Ok(())
}

/// The wait before the next reconnect: twice the last, at most
/// `BACKOFF_MAX`.
fn next_backoff(last: Duration) -> Duration {
    (last * 2).min(BACKOFF_MAX)
}

impl Daemon {
    /// One session after another, for ever.
    async fn stay_linked(self: Arc<Self>) -> Infallible {
        let mut backoff = Duration::from_secs(1);
        loop {
            match self.clone().session(&mut backoff).await {
                Ok(()) => crate::log("link closed"),
                Err(e) => crate::log(&format!("link: {e:#}")),
            }
            tokio::time::sleep(backoff).await;
            backoff = next_backoff(backoff);
        }
    }

    async fn connect(&self) -> anyhow::Result<Channel> {
        let cfg = &self.ctx.cfg;
        let ca = std::fs::read(&cfg.ca_cert)
            .with_context(|| format!("reading {}", cfg.ca_cert.display()))?;
        let tls = ClientTlsConfig::new()
            .ca_certificate(Certificate::from_pem(ca))
            .domain_name(cfg.tls_domain());
        let endpoint = Endpoint::from_shared(cfg.core_url.clone())?.tls_config(tls)?;
        let connected = fc_proto::link::connect(&endpoint).await;
        connected.map_err(anyhow::Error::msg)
    }

    fn authed<T>(&self, msg: T) -> anyhow::Result<tonic::Request<T>> {
        let mut req = tonic::Request::new(msg);
        req.metadata_mut().insert(
            "authorization",
            MetadataValue::try_from(format!("Bearer {}", self.token))?,
        );
        Ok(req)
    }

    fn register_request(&self) -> anyhow::Result<RegisterRequest> {
        let cfg = &self.ctx.cfg;
        let running = self
            .ctx
            .ledger
            .all()?
            .into_iter()
            .filter(|r| r.phase.is_live())
            .map(|r| {
                let (pgid, started_at) = match r.phase {
                    Phase::Started {
                        pgid,
                        started_at_ms,
                        ..
                    } => (
                        pgid,
                        Some((std::time::UNIX_EPOCH + Duration::from_millis(started_at_ms)).into()),
                    ),
                    Phase::Assigned
                    | Phase::Rejected { .. }
                    | Phase::Accepted { .. }
                    | Phase::Ended { .. } => (0, None),
                };
                RunningAttempt {
                    job_id: r.key.job_id,
                    attempt: r.key.attempt,
                    pgid,
                    started_at,
                }
            })
            .collect();
        // The spool is read after the ledger: an attempt ends in the spool
        // first, so one that ends meanwhile is `running`, `finished` or
        // both, and never missing from the Register (J106).
        let (spool, finished) = {
            let spool = self.ctx.outbox.spool();
            (spool.cursors(), spool.finished())
        };
        Ok(RegisterRequest {
            host_id: cfg.host_id.clone(),
            daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            boot_id: self.boot_id.clone(),
            tags: cfg.tags.clone(),
            resources: Some(host::resources(&cfg.work_root, &cfg.resources)),
            properties: Some(HostProperties {
                load_ceiling_pct: cfg.load_ceiling_pct,
                max_jobs: cfg.max_jobs,
            }),
            runtimes: self.ctx.runtimes.infos(),
            running,
            spool,
            last_cmd_seq_applied: self.last_cmd_seq.load(Ordering::SeqCst),
            finished,
        })
    }

    /// One Register + Link session; returns when the stream ends.
    async fn session(self: Arc<Self>, backoff: &mut Duration) -> anyhow::Result<()> {
        let core = self.connect().await?;
        self.session_on(core, backoff).await
    }

    async fn session_on(
        self: Arc<Self>,
        core: Channel,
        backoff: &mut Duration,
    ) -> anyhow::Result<()> {
        let mut client =
            HostLinkClient::new(core).max_decoding_message_size(fc_proto::link::MESSAGE_MAX);
        let register = client.register(self.authed(self.register_request()?)?);
        let reply = heard("Register", register).await?.into_inner();
        *backoff = Duration::from_secs(1);
        crate::log(&format!("registered, epoch {}", reply.session_epoch));
        self.ctx.runtimes.session_begins();
        self.on_register(&reply)?;

        let (tx, rx) = mpsc::channel(256);
        let mut req = self.authed(ReceiverStream::new(rx))?;
        req.metadata_mut()
            .insert("x-session-epoch", MetadataValue::from(reply.session_epoch));
        let mut inbound = heard("Link", client.link(req)).await?.into_inner();

        let acked: HashMap<String, u64> = reply
            .acked
            .iter()
            .map(|c| (c.boot_id.clone(), c.last_seq))
            .collect();
        let pump = tokio::spawn(pump(self.ctx.outbox.clone(), acked, tx));
        let beat_every = Duration::from_secs(u64::from(reply.heartbeat_s.max(1)));
        let beating = self.clone();
        let heartbeat = tokio::spawn(async move {
            let mut tick = tokio::time::interval(beat_every);
            tick.tick().await;
            loop {
                tick.tick().await;
                beating.ctx.send(Body::Heartbeat(Heartbeat {
                    load: Some(host::load(&beating.ctx.cfg.work_root)),
                    runtimes: beating.ctx.runtimes.infos(),
                }));
            }
        });
        let result = async {
            loop {
                match heard("the stream", inbound.message()).await? {
                    Some(msg) => self.on_core_msg(msg)?,
                    None => return Ok(()),
                }
            }
        }
        .await;
        pump.abort();
        heartbeat.abort();
        result
    }

    fn on_register(self: &Arc<Self>, reply: &RegisterReply) -> anyhow::Result<()> {
        for c in &reply.acked {
            self.ctx.outbox.spool().ack(&c.boot_id, c.last_seq)?;
        }
        // [S]/[MWE]: every disposition is KILL; ADOPT is v1 and handled as
        // KILL until adoption exists (batch 7).
        for d in &reply.dispositions {
            if d.action() == Action::Adopt {
                crate::log(&format!(
                    "ADOPT of {}/a{} is not supported; killing",
                    d.job_id, d.attempt
                ));
            }
            let key = AttemptKey {
                job_id: d.job_id.clone(),
                attempt: d.attempt,
            };
            self.kill(&key, Cause::CoreRestart, DEFAULT_GRACE)?;
        }
        if !reply.usage_probe_pool.is_empty() && !self.probe_started.swap(true, Ordering::SeqCst) {
            tokio::spawn(probe::run(
                self.ctx.clone(),
                reply.usage_probe_pool.clone(),
                self.tmux.clone(),
            ));
        }
        Ok(())
    }

    /// `cmd_seq` 0 marks a message that is not a command (an `Ack`); every
    /// other message is applied once, in order, and acked with `CmdAck`.
    fn on_core_msg(self: &Arc<Self>, msg: CoreMsg) -> anyhow::Result<()> {
        let Some(body) = msg.body else { return Ok(()) };
        if msg.cmd_seq == 0 {
            return self.apply(body);
        }
        let last = self.last_cmd_seq.load(Ordering::SeqCst);
        if msg.cmd_seq <= last {
            self.ctx.send(Body::CmdAck(CmdAck {
                cmd_seq: msg.cmd_seq,
            }));
            return Ok(());
        }
        if msg.cmd_seq != last + 1 {
            bail!("command gap: got cmd_seq {} after {last}", msg.cmd_seq);
        }
        self.apply(body)?;
        self.ctx.ledger.set_last_cmd_seq(msg.cmd_seq)?;
        self.last_cmd_seq.store(msg.cmd_seq, Ordering::SeqCst);
        self.ctx.send(Body::CmdAck(CmdAck {
            cmd_seq: msg.cmd_seq,
        }));
        Ok(())
    }

    fn apply(self: &Arc<Self>, body: core_msg::Body) -> anyhow::Result<()> {
        use core_msg::Body as B;
        // A command that names something unsafe is refused and still acked:
        // an error here would end the session, and the core would send the
        // same command again on the next one.
        if let Err(why) = wire::check(&body) {
            crate::log(&format!("a command of the core is refused: {why}"));
            if let B::Assign(a) = body {
                self.ctx.send(Body::Reject(Reject {
                    job_id: a.job_id,
                    attempt: a.attempt,
                    reason: Reason::Other as i32,
                    detail: why,
                }));
            }
            return Ok(());
        }
        match body {
            B::Assign(a) => self.assign(a)?,
            B::Kill(k) => {
                let grace = match k.grace_s {
                    0 => DEFAULT_GRACE,
                    s => Duration::from_secs(u64::from(s)),
                };
                self.kill(
                    &AttemptKey {
                        job_id: k.job_id,
                        attempt: k.attempt,
                    },
                    cause_of_kill_reason(&k.reason),
                    grace,
                )?;
            }
            B::Directive(d) => {
                let key = AttemptKey {
                    job_id: d.job_id,
                    attempt: d.attempt,
                };
                if let Some(tx) = self
                    .ctx
                    .live
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                {
                    // The attempt may have just ended and dropped its receiver.
                    tx.send(Control::Directive(d.text)).ok();
                }
            }
            B::TokenGrant(g) => self.ctx.creds.grant(&g),
            B::Cleanup(c) => {
                tokio::spawn(cleanup(self.ctx.clone(), c.task_id, c.paths));
            }
            B::Ack(a) => self.ctx.outbox.spool().ack(&a.boot_id, a.seq)?,
            B::Interrupt(i) => crate::log(&format!(
                "Interrupt of {}/a{}: claude -p has none (§3.8)",
                i.job_id, i.attempt
            )),
            B::BriefReply(r) => self.ctx.briefs.reply(r),
        }
        Ok(())
    }

    /// §2.3: a pair already held is answered with its status and never
    /// spawned again; a new pair is recorded durably before anything starts.
    fn assign(self: &Arc<Self>, mut a: Assign) -> anyhow::Result<()> {
        let key = AttemptKey {
            job_id: a.job_id.clone(),
            attempt: a.attempt,
        };
        let token = a.token.take();
        let held = self.ctx.ledger.get(&key)?;
        if let Some(token) = &token
            && held.as_ref().is_none_or(|r| r.phase.is_live())
        {
            self.ctx.creds.grant(token);
        }
        if let Some(rec) = held {
            self.answer_status(&rec);
            return Ok(());
        }
        let wt = a.worktree.clone().unwrap_or_default();
        let mut rec = AttemptRecord {
            key: key.clone(),
            task_id: wt.task_id,
            repo: wt.repo,
            phase: Phase::Assigned,
        };
        let mut live = self.ctx.live.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(max) = self.ctx.cfg.max_jobs
            && live.len() >= max as usize
        {
            let detail = format!("{} of {max} jobs running", live.len());
            self.ctx.creds.forget(&key);
            rec.phase = Phase::Rejected {
                reason: Reason::Capacity as i32,
                detail: detail.clone(),
            };
            self.ctx.ledger.put(&rec)?;
            self.ctx.send(Body::Reject(Reject {
                job_id: key.job_id,
                attempt: key.attempt,
                reason: Reason::Capacity as i32,
                detail,
            }));
            return Ok(());
        }
        self.ctx.ledger.put(&rec)?;
        let (tx, rx) = mpsc::unbounded_channel();
        live.insert(key, tx);
        tokio::spawn(attempt::run(self.ctx.clone(), a, rx));
        Ok(())
    }

    fn answer_status(&self, rec: &AttemptRecord) {
        let (job_id, attempt) = (rec.key.job_id.clone(), rec.key.attempt);
        match &rec.phase {
            Phase::Assigned | Phase::Ended { .. } => {}
            Phase::Rejected { reason, detail } => {
                self.ctx.send(Body::Reject(Reject {
                    job_id,
                    attempt,
                    reason: *reason,
                    detail: detail.clone(),
                }));
            }
            Phase::Accepted { .. } => self.ctx.send(Body::Accept(Accept { job_id, attempt })),
            Phase::Started {
                placed, pgid, pid, ..
            } => {
                self.ctx.send(Body::Accept(Accept {
                    job_id: job_id.clone(),
                    attempt,
                }));
                self.ctx.send(Body::Started(Started {
                    job_id,
                    attempt,
                    pgid: *pgid,
                    pid: *pid,
                    worktree_path: placed.worktree.display().to_string(),
                    branch: placed.branch.clone(),
                    base_sha: placed.base_sha.clone(),
                }));
            }
        }
    }

    /// A supervised attempt gets the kill through its control channel; one
    /// from before a restart is killed by pgid and marker.
    fn kill(&self, key: &AttemptKey, cause: Cause, grace: Duration) -> anyhow::Result<()> {
        if let Some(tx) = self
            .ctx
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
        {
            // The attempt may have just ended and dropped its receiver.
            tx.send(Control::Kill { cause, grace }).ok();
            return Ok(());
        }
        if let Some(rec) = self.ctx.ledger.get(key)?.filter(|r| r.phase.is_live()) {
            let ctx = self.ctx.clone();
            tokio::spawn(async move { attempt::kill_orphan(&ctx, rec, cause, grace).await });
        }
        Ok(())
    }
}

/// Sends every unacked spool entry, oldest series first, then each new one.
async fn pump(
    outbox: Outbox,
    mut sent: HashMap<String, u64>,
    tx: mpsc::Sender<fc_proto::hostlink::v1::DaemonMsg>,
) {
    loop {
        let batch = outbox
            .spool()
            .after(&|boot| sent.get(boot).copied().unwrap_or(0));
        for m in batch {
            sent.insert(m.boot_id.clone(), m.seq);
            // The link may have just closed; the session's end aborts this task.
            tx.send(m).await.ok();
        }
        outbox.changed().await;
    }
}

/// How often a cleanup looks again whether what it waits for is over.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// How long the cleanup of a judged run waits for an attempt that still runs
/// (F6-J38). A host that was away gets the kill of such an attempt and the
/// cleanup of its job together: this is the kill's grace and the 10 s of the
/// sweep after it. A kill whose reads of `/proc` hang takes up to a minute:
/// 10 s more for each of its two last looks at the group. The cleanup then
/// keeps the directory, and the core asks again when the daemon starts anew.
pub(crate) const RUN_ENDS: Duration = Duration::from_secs(40);
/// How long a cleanup waits for a process that was killed and still holds its
/// working directory.
const PROCESS_ENDS: Duration = Duration::from_secs(5);

/// Looks at `done` until it holds, for `limit` at most. Says whether it did.
async fn holds_within(limit: Duration, done: impl Fn() -> bool) -> bool {
    let until = tokio::time::Instant::now() + limit;
    while !done() {
        if tokio::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
    true
}

/// The core asks again on each new stream. One removal at a time for each mirror, so the
/// second finds the directory gone and does not walk it beside the first. A cleanup can
/// wait long for a fetch in its mirror, and only those of the same repo wait behind it.
/// What a run only read has no mirror, and its removals have the key `work_root`.
static REMOVING: git::Locks = LazyLock::new(Default::default);

fn have_ended<'a>(ctx: &Ctx, mut attempts: impl Iterator<Item = &'a AttemptKey>) -> bool {
    attempts.all(|key| {
        let record = ctx.ledger.get(key);
        record.is_ok_and(|r| r.is_none_or(|r| !r.phase.is_live()))
    })
}

/// Waits until no earlier attempt of the job runs here (F6-J151). At a
/// `Register` the core gives up the run that the daemon reports and sends the
/// next attempt at once, while the old run has the grace of its kill to end in.
/// An attempt outlasts the wait when it is still being placed, when the reads
/// of `/proc` in its kill hang, which can take a minute, or when no kill works.
/// A judged head is then placed beside it, and a worktree on its branch is
/// refused (F5-J110).
pub(crate) async fn earlier_attempts_end(ctx: &Ctx, rec: &AttemptRecord) {
    let mut earlier: Vec<AttemptKey> = Vec::new();
    for record in ctx.task_records(&rec.task_id).unwrap_or_default() {
        if record.key.job_id == rec.key.job_id && record.key.attempt < rec.key.attempt {
            earlier.push(record.key);
        }
    }
    if !holds_within(RUN_ENDS, || have_ended(ctx, earlier.iter())).await {
        crate::log(&format!(
            "{:?} is placed while an earlier attempt has not ended",
            rec.key
        ));
    }
}

/// Flow 6 §8, F6-J31: removes the directory of every attempt of a job that
/// judged a head. `attempts` are those the ledger holds, whatever became of
/// them: an attempt whose placement was cut off names no path.
async fn cleanup_judged(ctx: Arc<Ctx>, job_id: String, attempts: Vec<AttemptKey>) {
    let all_ended = holds_within(RUN_ENDS, || have_ended(&ctx, attempts.iter())).await;
    let _removing = git::locked(&REMOVING, &ctx.cfg.work_root).await;
    let until = tokio::time::Instant::now() + PROCESS_ENDS;
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    for key in attempts {
        let path = git::worktree_path(&ctx.cfg, &key.job_id, key.attempt);
        let path = path.display().to_string();
        let reason = if all_ended {
            remove_judged(&ctx, key, until).await
        } else {
            Some("running attempt".to_owned())
        };
        match reason {
            Some(reason) => kept.push(KeptPath { path, reason }),
            None => removed.push(path),
        }
    }
    ctx.send(Body::CleanupDone(CleanupDone {
        task_id: job_id,
        removed,
        kept,
    }));
}

/// Removes one attempt's directory, or says why it is still there.
async fn remove_judged(
    ctx: &Arc<Ctx>,
    key: AttemptKey,
    until: tokio::time::Instant,
) -> Option<String> {
    loop {
        let (ctx, key) = (ctx.clone(), key.clone());
        let removal = tokio::task::spawn_blocking(move || git::remove_judged(&ctx.cfg, &key));
        match removal.await.map_err(anyhow::Error::from).flatten() {
            Ok(None) => return None,
            Ok(Some(reason)) if tokio::time::Instant::now() >= until => {
                return Some(reason.to_owned());
            }
            Ok(Some(_)) => tokio::time::sleep(LOOK_AGAIN).await,
            Err(e) => return Some(format!("remove failed: {e:#}")),
        }
    }
}

/// Flow 6 §8: remove each worktree of the task that passes the keep rules.
/// The daemon knows by its ledger that `task_id` is a job without a task,
/// and then reads no path from the command.
async fn cleanup(ctx: Arc<Ctx>, task_id: String, paths: Vec<String>) {
    if let Err(e) = try_cleanup(ctx, &task_id, paths).await {
        crate::log(&format!("cleanup of {task_id}: {e}"));
    }
}

/// A run of the task that still lives here is one that the core has given up,
/// and its kill comes with the `Register` or behind it. The core asks once
/// for a task, so there is no answer before the run has ended (F6-J130). A
/// daemon that stops meanwhile leaves the request owed, and the next one gets
/// it again.
async fn try_cleanup(ctx: Arc<Ctx>, task_id: &str, paths: Vec<String>) -> std::io::Result<()> {
    let mut records = ctx.task_records(task_id)?;
    if !records.is_empty() && records.iter().all(AttemptRecord::is_judged) {
        let attempts = records.into_iter().map(|r| r.key).collect();
        cleanup_judged(ctx, task_id.to_owned(), attempts).await;
        return Ok(());
    }
    while records.iter().any(|r| r.phase.is_live()) {
        crate::log(&format!("the cleanup of {task_id} waits for its run"));
        let ended = || have_ended(&ctx, records.iter().map(|r| &r.key));
        holds_within(RUN_ENDS, ended).await;
        records = ctx.task_records(task_id)?;
    }
    let paths: Vec<PathBuf> = if paths.is_empty() {
        records
            .iter()
            .filter_map(|r| r.phase.placed().map(|p| p.worktree.clone()))
            .collect()
    } else {
        paths.into_iter().map(PathBuf::from).collect()
    };
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    for path in paths {
        let keep = |reason: &str| KeptPath {
            path: path.display().to_string(),
            reason: reason.to_owned(),
        };
        let rec = records
            .iter()
            .find(|r| r.phase.placed().is_some_and(|p| p.worktree == path));
        let repo = rec.map(|r| r.repo.clone()).unwrap_or_default();
        let _removing = git::locked(&REMOVING, &git::mirror_path(&ctx.cfg, &repo)).await;
        if !path.starts_with(&ctx.cfg.work_root) || path.components().any(|c| c.as_os_str() == "..")
        {
            kept.push(keep("outside the work root"));
        } else if !path.exists() && !git::is_half_removed(&path) {
            // The files beside it stay when something else removed it, or when
            // the daemon died between the two removals.
            beside::remove(&path);
            removed.push(path.display().to_string());
        } else if path.exists()
            && let Some(reason) = keep_reason(&path).await
        {
            kept.push(keep(&reason));
        } else {
            let branch = rec
                .and_then(|r| r.phase.placed())
                .map_or_else(|| format!("task/{task_id}"), |p| p.branch.clone());
            let in_use = || ctx.in_use(None);
            match git::remove(&ctx.cfg, &repo, &path, &branch, in_use).await {
                Ok(()) => removed.push(path.display().to_string()),
                Err(e) => kept.push(keep(&format!("remove failed: {e:#}"))),
            }
        }
    }
    ctx.send(Body::CleanupDone(CleanupDone {
        task_id: task_id.to_owned(),
        removed,
        kept,
    }));
    Ok(())
}

/// `git::keep_reason`, once a process that is about to end has had its time.
async fn keep_reason(path: &Path) -> Option<String> {
    holds_within(PROCESS_ENDS, || !git::has_process_under(path)).await;
    git::keep_reason(path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Desk;
    use crate::runtime::Runtimes;
    use fc_proto::hostlink::v1::host_link_server::{HostLink, HostLinkServer};
    use tokio_stream::StreamExt as _;

    #[tokio::test(start_paused = true)]
    async fn a_core_that_says_nothing_for_10_min_is_given_up() {
        let start = tokio::time::Instant::now();
        let error = heard("Register", std::future::pending::<Result<(), _>>()).await;
        assert_eq!(start.elapsed().as_secs(), 600);
        assert_eq!(
            error.unwrap_err().to_string(),
            "the core said nothing for 600s, at Register"
        );
        let refused = async { Err::<(), _>(tonic::Status::unavailable("down")) };
        let error = heard("Register", refused).await.unwrap_err();
        assert!(error.to_string().contains("down"), "{error}");
        assert_eq!(heard("Link", async { Ok(7) }).await.unwrap(), 7);
    }

    /// A core that takes a `Register`, answers it when `answers`, and then says one
    /// thing on the stream and nothing more.
    struct Silent {
        answers: bool,
    }

    #[tonic::codegen::async_trait]
    impl HostLink for Silent {
        async fn register(
            &self,
            _: tonic::Request<RegisterRequest>,
        ) -> Result<tonic::Response<RegisterReply>, tonic::Status> {
            if !self.answers {
                std::future::pending::<()>().await;
            }
            let heartbeat_s = 3600;
            Ok(tonic::Response::new(RegisterReply {
                heartbeat_s,
                ..RegisterReply::default()
            }))
        }

        type LinkStream = std::pin::Pin<
            Box<dyn tokio_stream::Stream<Item = Result<CoreMsg, tonic::Status>> + Send>,
        >;

        async fn link(
            &self,
            _: tonic::Request<tonic::Streaming<fc_proto::hostlink::v1::DaemonMsg>>,
        ) -> Result<tonic::Response<Self::LinkStream>, tonic::Status> {
            let one = tokio_stream::once(Ok(CoreMsg::default()));
            let never = tokio_stream::pending();
            Ok(tonic::Response::new(Box::pin(one.chain(never))))
        }
    }

    /// How a session with a silent core ends, and after how many seconds.
    async fn session_with(core: Silent) -> (String, u64) {
        let dir = tempfile::tempdir().unwrap();
        let ctx = unlinked(dir.path());
        let daemon = Arc::new(Daemon {
            boot_id: "boot-t".into(),
            token: "t".into(),
            last_cmd_seq: AtomicU64::new(0),
            probe_started: AtomicBool::new(false),
            tmux: Arc::new(probe::Tmux::new(ctx.cfg.tmux_socket())),
            ctx,
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tonic::transport::Server::builder().add_service(HostLinkServer::new(core));
        let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
        tokio::spawn(server.serve_with_incoming(incoming));
        let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
        let start = tokio::time::Instant::now();

        let mut backoff = Duration::ZERO;
        let ended = daemon.session_on(channel, &mut backoff).await;

        (ended.unwrap_err().to_string(), start.elapsed().as_secs())
    }

    /// The clock is paused, and goes on when nothing else can.
    #[tokio::test(start_paused = true)]
    async fn a_session_ends_when_the_core_says_nothing_at_any_point_of_it() {
        assert_eq!(
            session_with(Silent { answers: false }).await,
            (
                "the core said nothing for 600s, at Register".to_owned(),
                600
            )
        );
        assert_eq!(
            session_with(Silent { answers: true }).await,
            (
                "the core said nothing for 600s, at the stream".to_owned(),
                600
            )
        );
    }

    #[test]
    fn the_reconnect_wait_doubles_up_to_thirty_seconds() {
        let mut wait = Duration::from_secs(1);
        let mut seen = Vec::new();
        for _ in 0..7 {
            wait = next_backoff(wait);
            seen.push(wait.as_secs());
        }
        assert_eq!(seen, [2, 4, 8, 16, 30, 30, 30]);
    }

    /// The seconds until `holds_within(40 s)` answers for a condition that
    /// holds from `from_s` on, and its answer.
    async fn waited(from_s: u64) -> (u64, bool) {
        let start = tokio::time::Instant::now();
        let from = Duration::from_secs(from_s);
        let held = holds_within(Duration::from_secs(40), || start.elapsed() >= from).await;
        (start.elapsed().as_secs(), held)
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_ends_when_its_condition_holds_and_at_its_limit() {
        assert_eq!(waited(0).await, (0, true));
        assert_eq!(waited(39).await, (39, true));
        assert_eq!(waited(40).await, (40, true));
        assert_eq!(waited(41).await, (40, false));
    }

    /// A daemon in `dir` that is linked to no core.
    fn unlinked(dir: &Path) -> Arc<Ctx> {
        let config = dir.join("daemon.toml");
        let text = format!(
            "core_url = \"https://localhost:1\"\nca_cert = \"/ca\"\nhost_id = \"h\"\n\
             host_token_file = \"/t\"\nstate_dir = \"{d}/state\"\nwork_root = \"{d}/work\"\n\
             mirror_root = \"{d}/mirrors\"\n",
            d = dir.display()
        );
        std::fs::write(&config, text).unwrap();
        let cfg = Config::load(&config).unwrap();
        let outbox = Outbox::new(Spool::open(&cfg.state_dir.join("spool"), "boot-t").unwrap());
        Arc::new(Ctx {
            exe: "/unused".into(),
            outbox: outbox.clone(),
            ledger: Ledger::open(&cfg.state_dir).unwrap(),
            creds: Creds::new(outbox.clone()),
            briefs: Arc::new(Desk::new(outbox, "boot-t")),
            runtimes: Runtimes::default(),
            live: Mutex::default(),
            ending: Mutex::default(),
            procs: Procs::default(),
            cfg,
        })
    }

    /// The record of `J-1`, whose directory is named after `task_id`.
    fn recorded(ctx: &Ctx, task_id: &str, phase: Phase) {
        let key = AttemptKey {
            job_id: "J-1".into(),
            attempt: 1,
        };
        let record = AttemptRecord {
            key,
            task_id: task_id.into(),
            repo: String::new(),
            phase,
        };
        ctx.ledger.put(&record).unwrap();
    }

    /// How long attempt 2 of `J-1` waits, when attempt `n` of `job` runs for
    /// `lives_s`.
    async fn waits_for(job: &str, n: u32, lives_s: u64) -> u64 {
        let dir = tempfile::tempdir().unwrap();
        let ctx = unlinked(dir.path());
        let record = |job: &str, attempt, phase| AttemptRecord {
            key: AttemptKey {
                job_id: job.into(),
                attempt,
            },
            task_id: "T-1".into(),
            repo: String::new(),
            phase,
        };
        let own = record("J-1", 2, Phase::Assigned);
        ctx.ledger.put(&own).unwrap();
        ctx.ledger.put(&record(job, n, Phase::Assigned)).unwrap();
        let start = tokio::time::Instant::now();
        let ends = async {
            // No wait for a condition: it is how long the other attempt runs,
            // and the paused clock jumps it.
            tokio::time::sleep(Duration::from_secs(lives_s)).await;
            let ended = Phase::Ended { placed: None };
            ctx.ledger.put(&record(job, n, ended)).unwrap();
        };
        let waits = async {
            earlier_attempts_end(&ctx, &own).await;
            start.elapsed().as_secs()
        };
        tokio::join!(waits, ends).0
    }

    #[tokio::test(start_paused = true)]
    async fn an_attempt_waits_for_an_earlier_one_of_its_job_and_40_seconds_at_most() {
        assert_eq!(waits_for("J-1", 1, 3).await, 3);
        assert_eq!(waits_for("J-1", 1, 100).await, 40);
        assert_eq!(waits_for("J-1", 3, 100).await, 0, "a later attempt");
        assert_eq!(waits_for("J-0", 1, 100).await, 0, "another job");
    }

    /// Runs the test above by itself and reads its stderr, which is the log.
    #[test]
    fn only_an_attempt_that_outlasts_the_wait_is_in_the_log() {
        let test =
            "link::tests::an_attempt_waits_for_an_earlier_one_of_its_job_and_40_seconds_at_most";
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .output()
            .unwrap();

        let log = String::from_utf8(ran.stderr).unwrap();
        let placed = "is placed while an earlier attempt has not ended";
        let told = log.lines().filter(|l| l.ends_with(placed)).count();
        assert_eq!(told, 1, "{log}");
    }

    fn sent(ctx: &Ctx) -> Vec<Body> {
        let sent = ctx.outbox.spool().after(&|_| 0);
        sent.into_iter().filter_map(|m| m.body).collect()
    }

    /// The attempt was assigned after the cleanup had looked at the runs of its task, and
    /// has no process yet.
    #[tokio::test]
    async fn a_cleanup_keeps_the_worktree_of_an_attempt_that_is_about_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = unlinked(dir.path());
        recorded(&ctx, "T-2", Phase::Assigned);
        let worktree = dir.path().join("work/T-2/a1");
        let init = ["init", "-q", &worktree.to_string_lossy()];
        git::git(dir.path(), &init).await.unwrap();
        let me = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let pushed = [&me[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat();
        git::git(&worktree, &pushed).await.unwrap();
        let of_origin = ["update-ref", "refs/remotes/origin/main", "HEAD"];
        git::git(&worktree, &of_origin).await.unwrap();
        assert_eq!(keep_reason(&worktree).await, None);

        let path = worktree.display().to_string();
        cleanup(ctx.clone(), "T-1".into(), vec![path.clone()]).await;

        let reason = format!(
            "remove failed: the worktree {path} is in use: attempt 1 of J-1 still runs there"
        );
        let kept = CleanupDone {
            task_id: "T-1".into(),
            removed: Vec::new(),
            kept: vec![KeptPath { path, reason }],
        };
        assert_eq!(sent(&ctx), [Body::CleanupDone(kept)]);
        assert!(worktree.exists());
    }

    /// No kill arrives for the attempt. A test of the real daemon would wait
    /// the 40 s.
    #[tokio::test(start_paused = true)]
    async fn an_attempt_that_outlasts_the_wait_keeps_its_directory() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = unlinked(dir.path());
        recorded(&ctx, "J-1", Phase::Assigned);
        let of_attempt = dir.path().join("work/J-1/a1");
        std::fs::create_dir_all(&of_attempt).unwrap();

        cleanup(ctx.clone(), "J-1".into(), Vec::new()).await;

        let kept = KeptPath {
            path: of_attempt.display().to_string(),
            reason: "running attempt".into(),
        };
        let answer = CleanupDone {
            task_id: "J-1".into(),
            removed: Vec::new(),
            kept: vec![kept],
        };
        assert_eq!(sent(&ctx), [Body::CleanupDone(answer)]);
        assert!(of_attempt.exists());
    }

    /// The core asks once for a task, so an answer that kept the worktree for
    /// its run would leave it there for good.
    #[tokio::test(start_paused = true)]
    async fn the_cleanup_of_a_task_has_no_answer_while_its_run_lives() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = unlinked(dir.path());
        recorded(&ctx, "T-1", Phase::Assigned);
        let gone = dir.path().join("work/T-1/a1").display().to_string();
        let asked = tokio::spawn(cleanup(ctx.clone(), "T-1".into(), vec![gone.clone()]));

        // Shows that nothing comes, so there is no condition to poll for. The
        // clock is stopped, and the hour takes no time.
        tokio::time::sleep(Duration::from_secs(3600)).await;
        let in_an_hour = sent(&ctx);
        recorded(&ctx, "T-1", Phase::Ended { placed: None });
        asked.await.unwrap();

        let answer = CleanupDone {
            task_id: "T-1".into(),
            removed: vec![gone],
            kept: Vec::new(),
        };
        assert_eq!(in_an_hour, []);
        assert_eq!(sent(&ctx), [Body::CleanupDone(answer)]);
    }
}
