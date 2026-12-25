//! A scripted daemon over the real `HostLink` protocol: it registers, links,
//! spools every message until the core acks it, replays the spool after a
//! reconnect, applies each command once by `cmd_seq`, and runs each
//! `(job, attempt)` at most once (flow 5 §2.3). A run sends Accept, Started
//! and one turn; once the core has acked all three it pushes the task branch
//! to the file GitHub and reports a finish with the attested head. A run on
//! a head to judge gives `notes` on it.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_core::convert::proto_time;
use fc_domain::Timestamp;
use fc_github::FileFake;
use fc_proto::hostlink::v1 as pb;
use fc_proto::hostlink::v1::host_link_client::HostLinkClient;
use pb::core_msg::Body as Cmd;
use pb::daemon_msg::Body;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Certificate, ClientTlsConfig, Endpoint};

pub const BOOT: &str = "daemon-boot-1";

type Key = (String, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Done,
    Killed,
}

#[derive(Debug, Clone)]
struct Run {
    task_id: String,
    repo: String,
    branch: String,
    judges: bool,
    phase: Phase,
}

#[derive(Default)]
pub struct Shared {
    seq: u64,
    spool: Vec<pb::DaemonMsg>,
    last_cmd_applied: u64,
    runs: BTreeMap<Key, Run>,
    out: Option<mpsc::Sender<pb::DaemonMsg>>,
    /// Runtime starts per (job, attempt): never more than one.
    pub starts: BTreeMap<Key, u32>,
    /// `Assign` messages received per (job, attempt), resends included.
    pub assigns: BTreeMap<Key, u32>,
    pub last_assign: Option<pb::Assign>,
    pub cleanups: Vec<String>,
    pub sessions: u32,
    /// The outcome of each task's run that pushes nothing.
    outcomes: BTreeMap<String, serde_json::Value>,
    /// While set, the daemon opens no new session.
    offline: bool,
    /// While set, no run ends by itself.
    held: bool,
}

pub struct StubDaemon {
    pub shared: Arc<Mutex<Shared>>,
    config: Config,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for StubDaemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
struct Config {
    endpoint: String,
    ca: PathBuf,
    host_id: String,
    token: String,
    fake: PathBuf,
}

impl StubDaemon {
    pub fn spawn(endpoint: String, ca: PathBuf, host_id: &str, token: &str, fake: PathBuf) -> Self {
        let config = Config {
            endpoint,
            ca,
            host_id: host_id.into(),
            token: token.into(),
            fake,
        };
        let shared = Arc::new(Mutex::new(Shared::default()));
        let task = tokio::spawn(sessions(config.clone(), shared.clone()));
        Self {
            shared,
            config,
            task,
        }
    }

    pub fn starts(&self) -> BTreeMap<Key, u32> {
        self.shared.lock().unwrap().starts.clone()
    }

    pub fn last_assign(&self) -> pb::Assign {
        self.shared.lock().unwrap().last_assign.clone().unwrap()
    }

    /// Every run of the task ends with `outcome` and pushes nothing.
    pub fn ends_with(&self, task_id: &str, outcome: serde_json::Value) {
        let mut shared = self.shared.lock().unwrap();
        shared.outcomes.insert(task_id.into(), outcome);
    }

    /// Whether the daemon stays away once its session ends.
    pub fn stay_offline(&self, offline: bool) {
        self.shared.lock().unwrap().offline = offline;
    }

    /// Whether every run goes on until this is taken back. Then a run ends as
    /// soon as the core has acked it, or at once if it has.
    pub fn hold_runs(&self, held: bool) {
        let mut shared = self.shared.lock().unwrap();
        shared.held = held;
        finish_acked_runs(&self.config, &mut shared);
    }

    /// The usage probe of the pool `sub` shows this share of the 5 h window,
    /// and nothing used of the week.
    pub fn shows_usage(&self, five_h_pct: f32, five_h_resets_at: Timestamp) {
        let sample = pb::UsageSample {
            pool: "sub".into(),
            five_h_pct,
            five_h_resets_at: Some(proto_time(five_h_resets_at)),
            sampled_at: Some(now()),
            source: pb::usage_sample::Source::Probe as i32,
            ..Default::default()
        };
        emit(&mut self.shared.lock().unwrap(), Body::UsageSample(sample));
    }

    pub fn cleanups(&self) -> Vec<String> {
        self.shared.lock().unwrap().cleanups.clone()
    }
}

/// Reconnects for as long as the test runs, as the daemon does (§3.4).
async fn sessions(config: Config, shared: Arc<Mutex<Shared>>) {
    loop {
        let offline = shared.lock().unwrap().offline;
        if !offline {
            // Every session ends in a reconnect, whatever its outcome.
            session(&config, &shared).await.ok();
        }
        shared.lock().unwrap().out = None;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn now() -> prost_types::Timestamp {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    prost_types::Timestamp {
        seconds: i64::try_from(d.as_secs()).unwrap(),
        nanos: i32::try_from(d.subsec_nanos()).unwrap(),
    }
}

fn with_bearer<T>(body: T, token: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(body);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    request
}

async fn session(
    config: &Config,
    shared: &Arc<Mutex<Shared>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tls = ClientTlsConfig::new()
        .ca_certificate(Certificate::from_pem(std::fs::read(&config.ca)?))
        .domain_name("127.0.0.1");
    let channel = Endpoint::from_shared(config.endpoint.clone())?
        .tls_config(tls)?
        .connect()
        .await?;
    let mut client = HostLinkClient::new(channel);
    let register = {
        let shared = shared.lock().unwrap();
        pb::RegisterRequest {
            host_id: config.host_id.clone(),
            daemon_version: "stub".into(),
            protocol_major: 1,
            protocol_minor: 4,
            boot_id: BOOT.into(),
            tags: vec!["linux".into()],
            resources: Some(pb::Resources {
                cores: 16,
                ram_mb: 65_536,
                disk_gb_free: 500,
                disk_gb_total: 1_000,
            }),
            properties: Some(pb::HostProperties::default()),
            runtimes: vec![pb::RuntimeInfo {
                runtime: "fake".into(),
                version: "1".into(),
                available: true,
                slots: 2,
                probe_detail: String::new(),
            }],
            running: shared
                .runs
                .iter()
                .filter(|(_, run)| run.phase == Phase::Running)
                .map(|((job_id, attempt), _)| pb::RunningAttempt {
                    job_id: job_id.clone(),
                    attempt: *attempt,
                    pgid: 4242,
                    started_at: Some(now()),
                })
                .collect(),
            finished: shared.spool.iter().filter_map(finished).collect(),
            spool: vec![pb::SpoolCursor {
                boot_id: BOOT.into(),
                last_seq: shared.seq,
            }],
            last_cmd_seq_applied: shared.last_cmd_applied,
        }
    };
    let reply = client
        .register(with_bearer(register, &config.token))
        .await?
        .into_inner();

    let (tx, rx) = mpsc::channel(1024);
    {
        let mut shared = shared.lock().unwrap();
        shared.sessions += 1;
        for cursor in reply.acked.iter().filter(|c| c.boot_id == BOOT) {
            shared.spool.retain(|m| m.seq > cursor.last_seq);
        }
        for d in &reply.dispositions {
            let key = (d.job_id.clone(), d.attempt);
            if let Some(run) = shared
                .runs
                .get_mut(&key)
                .filter(|r| r.phase == Phase::Running)
            {
                run.phase = Phase::Killed;
                emit(&mut shared, death(&key, pb::Cause::CoreRestart));
            }
        }
        for msg in &shared.spool {
            tx.try_send(msg.clone()).unwrap();
        }
        shared.out = Some(tx);
    }
    let mut link = with_bearer(ReceiverStream::new(rx), &config.token);
    link.metadata_mut().insert(
        "x-session-epoch",
        reply.session_epoch.to_string().parse().unwrap(),
    );
    let mut inbound = client.link(link).await?.into_inner();
    while let Some(msg) = inbound.message().await? {
        handle(config, shared, msg);
    }
    Ok(())
}

fn emit(shared: &mut Shared, body: Body) {
    shared.seq += 1;
    let msg = pb::DaemonMsg {
        boot_id: BOOT.into(),
        seq: shared.seq,
        ts_host: Some(now()),
        body: Some(body),
    };
    shared.spool.push(msg.clone());
    if let Some(out) = &shared.out {
        // The spool keeps the message; a full or closed link replays it on reconnect.
        out.try_send(msg).ok();
    }
}

fn death(key: &Key, cause: pb::Cause) -> Body {
    Body::Death(pb::Death {
        job_id: key.0.clone(),
        attempt: key.1,
        cause: cause as i32,
        exit: Some(pb::Exit {
            code: None,
            signal: Some(15),
            runtime_subtype: String::new(),
        }),
        ..Default::default()
    })
}

/// The run that ended with this spooled message.
fn finished(msg: &pb::DaemonMsg) -> Option<pb::FinishedAttempt> {
    let Some(Body::Result(result)) = &msg.body else {
        return None;
    };
    Some(pb::FinishedAttempt {
        job_id: result.job_id.clone(),
        attempt: result.attempt,
        boot_id: msg.boot_id.clone(),
        seq: msg.seq,
    })
}

/// The (job, attempt) a spooled message belongs to.
fn run_of(msg: &pb::DaemonMsg) -> Option<Key> {
    match msg.body.as_ref()? {
        Body::Accept(m) => Some((m.job_id.clone(), m.attempt)),
        Body::Started(m) => Some((m.job_id.clone(), m.attempt)),
        Body::RuntimeEvent(m) => Some((m.job_id.clone(), m.attempt)),
        Body::Reject(_)
        | Body::ResourceSample(_)
        | Body::BriefUpdate(_)
        | Body::Result(_)
        | Body::Death(_)
        | Body::Heartbeat(_)
        | Body::UsageSample(_)
        | Body::TokenRequest(_)
        | Body::Attachment(_)
        | Body::CleanupDone(_)
        | Body::CmdAck(_)
        | Body::UsageProbe(_) => None,
    }
}

fn handle(config: &Config, shared: &Arc<Mutex<Shared>>, msg: pb::CoreMsg) {
    let mut shared = shared.lock().unwrap();
    if msg.cmd_seq > 0 {
        if msg.cmd_seq <= shared.last_cmd_applied {
            return;
        }
        shared.last_cmd_applied = msg.cmd_seq;
    }
    match msg.body {
        Some(Cmd::Ack(ack)) if ack.boot_id == BOOT => {
            shared.spool.retain(|m| m.seq > ack.seq);
            finish_acked_runs(config, &mut shared);
        }
        Some(Cmd::Assign(assign)) => {
            let key = (assign.job_id.clone(), assign.attempt);
            *shared.assigns.entry(key.clone()).or_default() += 1;
            shared.last_assign = Some(assign.clone());
            // A held (job, attempt) is never started again (F5-J3).
            if !shared.runs.contains_key(&key) {
                let worktree = assign.worktree.unwrap_or_default();
                *shared.starts.entry(key.clone()).or_default() += 1;
                shared.runs.insert(
                    key.clone(),
                    Run {
                        task_id: worktree.task_id.clone(),
                        repo: worktree.repo.clone(),
                        branch: worktree.branch.clone(),
                        judges: worktree.judged_head,
                        phase: Phase::Running,
                    },
                );
                emit(
                    &mut shared,
                    Body::Accept(pb::Accept {
                        job_id: key.0.clone(),
                        attempt: key.1,
                    }),
                );
                emit(
                    &mut shared,
                    Body::Started(pb::Started {
                        job_id: key.0.clone(),
                        attempt: key.1,
                        pgid: 4242,
                        pid: 4243,
                        worktree_path: format!("/work/{}/a{}", worktree.task_id, key.1),
                        branch: worktree.branch,
                        base_sha: super::BASE.into(),
                    }),
                );
                emit(
                    &mut shared,
                    Body::RuntimeEvent(pb::RuntimeEvent {
                        job_id: key.0.clone(),
                        attempt: key.1,
                        job_seq: 1,
                        kind: Some(pb::runtime_event::Kind::Turn(pb::Turn {
                            turn_no: 1,
                            input_tokens: 100,
                            output_tokens: 20,
                            cache_read_tokens: 0,
                            cache_write_tokens: 0,
                            context_tokens: 120,
                        })),
                    }),
                );
            }
        }
        Some(Cmd::Kill(kill)) => {
            let key = (kill.job_id.clone(), kill.attempt);
            if let Some(run) = shared
                .runs
                .get_mut(&key)
                .filter(|r| r.phase == Phase::Running)
            {
                run.phase = Phase::Killed;
                let cause = match kill.reason.as_str() {
                    "core-restart" => pb::Cause::CoreRestart,
                    "cancelled" => pb::Cause::Cancelled,
                    "budget-exceeded" => pb::Cause::BudgetExceeded,
                    _ => pb::Cause::Unknown,
                };
                emit(&mut shared, death(&key, cause));
            }
        }
        Some(Cmd::Cleanup(cleanup)) => {
            shared.cleanups.push(cleanup.task_id.clone());
            emit(
                &mut shared,
                Body::CleanupDone(pb::CleanupDone {
                    task_id: cleanup.task_id,
                    removed: cleanup.paths,
                    kept: vec![],
                }),
            );
        }
        _ => {}
    }
    if msg.cmd_seq > 0 {
        let cmd_seq = msg.cmd_seq;
        emit(&mut shared, Body::CmdAck(pb::CmdAck { cmd_seq }));
    }
}

/// A run whose Accept, Started and turn the core has all acked pushes its
/// branch and reports its result.
fn finish_acked_runs(config: &Config, shared: &mut Shared) {
    if shared.held {
        return;
    }
    let pending: Vec<Key> = shared.spool.iter().filter_map(run_of).collect();
    let ready: Vec<Key> = shared
        .runs
        .iter()
        .filter(|(key, run)| run.phase == Phase::Running && !pending.contains(key))
        .map(|(key, _)| key.clone())
        .collect();
    for key in ready {
        let run = shared.runs.get_mut(&key).unwrap();
        run.phase = Phase::Done;
        let run = run.clone();
        let (payload, branch) = if run.judges {
            (notes(), None)
        } else if let Some(outcome) = shared.outcomes.get(&run.task_id) {
            (worker_result(outcome), None)
        } else {
            let (payload, branch) = pushed(config, &key, &run);
            (payload, Some(branch))
        };
        emit(
            shared,
            Body::Result(pb::Result {
                job_id: key.0.clone(),
                attempt: key.1,
                payload_json: serde_json::to_vec(&payload).unwrap(),
                exit: Some(pb::Exit {
                    code: Some(0),
                    signal: None,
                    runtime_subtype: "success".into(),
                }),
                totals: Some(pb::Totals {
                    turns: 1,
                    input_tokens: 100,
                    output_tokens: 20,
                    ..Default::default()
                }),
                branch,
                result_resumed: false,
                raw_tail_ref: String::new(),
            }),
        );
    }
}

/// Pushes the run's branch, and gives its result with the attested head.
fn pushed(config: &Config, key: &Key, run: &Run) -> (serde_json::Value, pb::BranchAttestation) {
    let digest = fc_github::fingerprint(&format!("{}/{}", key.0, key.1));
    let head = format!("{:0<40}", &digest["sha256:".len()..]);
    let fake = FileFake::open(&config.fake);
    fake.push(&run.repo.as_str().into(), &run.branch, &head)
        .unwrap();
    let payload = worker_result(&serde_json::json!({
        "outcome": "finish",
        "branch": {"name": run.branch, "head_sha": head},
        "pr": {"title": "add a health endpoint", "body_md": "GET /healthz answers 200"}
    }));
    let branch = pb::BranchAttestation {
        repo: run.repo.clone(),
        branch: run.branch.clone(),
        remote_head_sha: head,
        read_at: Some(now()),
        absent: false,
    };
    (payload, branch)
}

/// It asks the question that `needs_decision` names.
fn worker_result(payload: &serde_json::Value) -> serde_json::Value {
    let questions = payload["needs_decision"].as_str().map(|key| {
        [serde_json::json!({"key": key, "question": "which store?", "context": "both are in use"})]
    });
    serde_json::json!({
        "schema": "worker/1",
        "kind": "worker",
        "questions": questions,
        "payload": payload,
        "brief_final": {
            "finished": "the endpoint answers 200",
            "done": ["added the route"],
            "verified": [{"claim": "the test passes", "command": "cargo test healthz"}],
            "decisions": [],
            "dead_ends": [],
            "next_step": "none"
        }
    })
}

fn notes() -> serde_json::Value {
    serde_json::json!({
        "schema": "review/1",
        "kind": "review",
        "payload": {
            "verdict": "notes",
            "findings": [{"file": "src/main.rs", "what": "one word", "why": "it says little",
                "way_out": "say what it serves", "blocking": false}],
            "summary": "one note"
        },
        "brief_final": {"finished": "reviewed the head", "done": [], "verified": [],
            "decisions": [], "dead_ends": [], "next_step": "none"}
    })
}
