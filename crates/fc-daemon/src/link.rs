//! Register, the `Link` stream and the core's commands (flow 5 §3.2–§3.5):
//! reconnect with backoff, spool replay, commands applied in `cmd_seq`
//! order, dispositions, heartbeats.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, bail};
use fc_proto::hostlink::v1::{
    Accept, Assign, Cause, CleanupDone, CmdAck, CoreMsg, Heartbeat, HostProperties, KeptPath,
    RegisterReply, RegisterRequest, Reject, RunningAttempt, Started, core_msg, daemon_msg::Body,
    disposition::Action, host_link_client::HostLinkClient, reject::Reason,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::metadata::MetadataValue;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};

use crate::attempt::{self, Control, Ctx};
use crate::config::Config;
use crate::cred::Creds;
use crate::ledger::{AttemptKey, AttemptRecord, Ledger, Phase};
use crate::runtime::{ClaudeCli, Fake, Runtime};
use crate::spool::{Outbox, Spool};
use crate::stream::cause_of_kill_reason;
use crate::{git, host, probe, wire};

pub const PROTOCOL_MAJOR: u32 = 1;
/// 1: a judged head and its base come from the remote and not from the
/// mirror (F5-J39).
pub const PROTOCOL_MINOR: u32 = 1;
/// `Kill.grace_s` when the core leaves it 0, and the grace of a disposition
/// KILL, which carries none (F5-J14).
const DEFAULT_GRACE: Duration = Duration::from_secs(30);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

pub struct Daemon {
    ctx: Arc<Ctx>,
    boot_id: String,
    token: String,
    last_cmd_seq: AtomicU64,
    probe_started: AtomicBool,
}

pub async fn run(cfg: Config) -> anyhow::Result<()> {
    for dir in [&cfg.state_dir, &cfg.work_root, &cfg.mirror_root] {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::set_permissions(
        &cfg.state_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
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
            "claude-cli" => Arc::new(ClaudeCli::detect(rc)),
            _ => Arc::new(Fake::new(rc)?),
        };
        crate::log(&format!("runtime {name}: {:?}", rt.info()));
        runtimes.insert(name.clone(), rt);
    }
    let daemon = Arc::new(Daemon {
        token: cfg.host_token()?,
        last_cmd_seq: AtomicU64::new(ledger.last_cmd_seq()?),
        ctx: Arc::new(Ctx {
            exe: std::env::current_exe()?,
            cfg,
            outbox: outbox.clone(),
            ledger,
            creds: creds.clone(),
            briefs: briefs.clone(),
            runtimes,
            live: Mutex::default(),
            ending: Mutex::default(),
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

    let mut backoff = Duration::from_secs(1);
    loop {
        match daemon.clone().session(&mut backoff).await {
            Ok(()) => crate::log("link closed"),
            Err(e) => crate::log(&format!("link: {e:#}")),
        }
        tokio::time::sleep(backoff).await;
        backoff = next_backoff(backoff);
    }
}

/// The wait before the next reconnect: twice the last, at most
/// `BACKOFF_MAX`.
fn next_backoff(last: Duration) -> Duration {
    (last * 2).min(BACKOFF_MAX)
}

impl Daemon {
    async fn connect(&self) -> anyhow::Result<Channel> {
        let cfg = &self.ctx.cfg;
        let ca = std::fs::read(&cfg.ca_cert)
            .with_context(|| format!("reading {}", cfg.ca_cert.display()))?;
        let tls = ClientTlsConfig::new()
            .ca_certificate(Certificate::from_pem(ca))
            .domain_name(cfg.tls_domain());
        Ok(Endpoint::from_shared(cfg.core_url.clone())?
            .tls_config(tls)?
            .connect()
            .await?)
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
            runtimes: self
                .ctx
                .runtimes
                .values()
                .map(|r| r.info().clone())
                .collect(),
            running,
            spool,
            last_cmd_seq_applied: self.last_cmd_seq.load(Ordering::SeqCst),
            finished,
        })
    }

    /// One Register + Link session; returns when the stream ends.
    async fn session(self: Arc<Self>, backoff: &mut Duration) -> anyhow::Result<()> {
        let mut client = HostLinkClient::new(self.connect().await?)
            .max_decoding_message_size(fc_proto::link::MESSAGE_MAX);
        let reply = client
            .register(self.authed(self.register_request()?)?)
            .await?
            .into_inner();
        *backoff = Duration::from_secs(1);
        crate::log(&format!("registered, epoch {}", reply.session_epoch));
        self.on_register(&reply)?;

        let (tx, rx) = mpsc::channel(256);
        let mut req = self.authed(ReceiverStream::new(rx))?;
        req.metadata_mut()
            .insert("x-session-epoch", MetadataValue::from(reply.session_epoch));
        let mut inbound = client.link(req).await?.into_inner();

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
                    runtimes: beating
                        .ctx
                        .runtimes
                        .values()
                        .map(|r| r.info().clone())
                        .collect(),
                }));
            }
        });
        let result = async {
            loop {
                match inbound.message().await? {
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
            tokio::spawn(probe::run(self.ctx.clone(), reply.usage_probe_pool.clone()));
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

/// Flow 6 §8: remove each worktree of the task that passes the keep rules.
async fn cleanup(ctx: Arc<Ctx>, task_id: String, paths: Vec<String>) {
    let records = match ctx.task_records(&task_id) {
        Ok(records) => records,
        Err(e) => {
            crate::log(&format!("cleanup of {task_id}: {e}"));
            return;
        }
    };
    let paths: Vec<PathBuf> = if paths.is_empty() {
        records
            .iter()
            .filter_map(|r| r.phase.placed().map(|p| p.worktree.clone()))
            .collect()
    } else {
        paths.into_iter().map(PathBuf::from).collect()
    };
    let running = records.iter().any(|r| r.phase.is_live());
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    for path in paths {
        let keep = |reason: &str| KeptPath {
            path: path.display().to_string(),
            reason: reason.to_owned(),
        };
        if !path.starts_with(&ctx.cfg.work_root) || path.components().any(|c| c.as_os_str() == "..")
        {
            kept.push(keep("outside the work root"));
        } else if running {
            kept.push(keep("running attempt"));
        } else if !path.exists() {
            removed.push(path.display().to_string());
        } else if let Some(reason) = git::keep_reason(&path).await {
            kept.push(keep(&reason));
        } else {
            let rec = records
                .iter()
                .find(|r| r.phase.placed().is_some_and(|p| p.worktree == path));
            let repo = rec.map(|r| r.repo.clone()).unwrap_or_default();
            let branch = rec
                .and_then(|r| r.phase.placed())
                .map_or_else(|| format!("task/{task_id}"), |p| p.branch.clone());
            match git::remove(&ctx.cfg, &repo, &path, &branch).await {
                Ok(()) => removed.push(path.display().to_string()),
                Err(e) => kept.push(keep(&format!("remove failed: {e:#}"))),
            }
        }
    }
    ctx.send(Body::CleanupDone(CleanupDone {
        task_id,
        removed,
        kept,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
