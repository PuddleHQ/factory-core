//! The test harness: a stand-in core serving `HostLink` over TLS, and a host
//! with a local bare repo as the remote and a config for the daemon.
#![allow(dead_code, reason = "each test binary uses part of this shared module")]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fc_proto::hostlink::v1::{
    Assign, CoreMsg, DaemonMsg, RegisterReply, RegisterRequest, TokenGrant, Worktree, core_msg,
    daemon_msg::Body,
    host_link_server::{HostLink, HostLinkServer},
    runtime_event::Kind,
};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::transport::{Identity, Server, ServerTlsConfig};
use tonic::{Request, Response, Status, Streaming};

pub const WAIT: Duration = Duration::from_secs(30);
/// A grace that no test may wait out: longer than `WAIT`, so a kill that waits
/// for the end of the grace fails its test, however slow the machine is.
pub const LONG_GRACE: Duration = Duration::from_mins(2);

// ---------- the stand-in core ----------

pub struct Link {
    inbound: Streaming<DaemonMsg>,
    pub out: mpsc::Sender<Result<CoreMsg, Status>>,
    pub epoch: String,
    /// The command acks received, in order. The daemon acks a command once
    /// its number is on disk, while other tasks spool the messages the
    /// command causes. Where an ack falls among those is not fixed, so the
    /// acks are read apart from every other message.
    pub acks: Vec<DaemonMsg>,
    /// Received and not yet handed out by `next`.
    held: VecDeque<DaemonMsg>,
}

pub struct Stub {
    pub registers: mpsc::UnboundedSender<(RegisterRequest, String)>,
    pub replies: Mutex<mpsc::UnboundedReceiver<RegisterReply>>,
    pub links: mpsc::UnboundedSender<Link>,
    pub down: Arc<AtomicBool>,
}

#[tonic::codegen::async_trait]
impl HostLink for Stub {
    async fn register(
        &self,
        req: Request<RegisterRequest>,
    ) -> Result<Response<RegisterReply>, Status> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Status::unavailable("the core is down"));
        }
        let auth = req
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        self.registers
            .send((req.into_inner(), auth))
            .map_err(|_| Status::unavailable("test gone"))?;
        let reply = self
            .replies
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| Status::unavailable("test gone"))?;
        Ok(Response::new(reply))
    }

    type LinkStream = ReceiverStream<Result<CoreMsg, Status>>;

    async fn link(
        &self,
        req: Request<Streaming<DaemonMsg>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        let epoch = req
            .metadata()
            .get("x-session-epoch")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let (out, rx) = mpsc::channel(64);
        self.links
            .send(Link {
                inbound: req.into_inner(),
                out,
                epoch,
                acks: Vec::new(),
                held: VecDeque::new(),
            })
            .map_err(|_| Status::unavailable("test gone"))?;
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

pub struct Core {
    pub registers: mpsc::UnboundedReceiver<(RegisterRequest, String)>,
    pub replies: mpsc::UnboundedSender<RegisterReply>,
    pub links: mpsc::UnboundedReceiver<Link>,
    /// While set, every `Register` fails `unavailable`.
    pub down: Arc<AtomicBool>,
    pub port: u16,
    pub ca_pem: String,
}

impl Core {
    pub async fn start() -> Self {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let (cert_pem, key_pem) = (cert.cert.pem(), cert.signing_key.serialize_pem());
        let (reg_tx, registers) = mpsc::unbounded_channel();
        let (replies, reply_rx) = mpsc::unbounded_channel();
        let (link_tx, links) = mpsc::unbounded_channel();
        let down = Arc::new(AtomicBool::new(false));
        let stub = Stub {
            registers: reg_tx,
            replies: Mutex::new(reply_rx),
            links: link_tx,
            down: down.clone(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let tls = ServerTlsConfig::new().identity(Identity::from_pem(&cert_pem, &key_pem));
        let server = Server::builder()
            .tls_config(tls)
            .unwrap()
            .add_service(HostLinkServer::new(stub));
        tokio::spawn(server.serve_with_incoming(TcpListenerStream::new(listener)));
        Self {
            registers,
            replies,
            links,
            down,
            port,
            ca_pem: cert_pem,
        }
    }

    pub async fn register(&mut self) -> (RegisterRequest, String) {
        tokio::time::timeout(WAIT, self.registers.recv())
            .await
            .expect("Register in time")
            .unwrap()
    }

    pub async fn reply(&mut self, reply: RegisterReply) -> Link {
        self.replies.send(reply).unwrap();
        tokio::time::timeout(WAIT, self.links.recv())
            .await
            .expect("Link in time")
            .unwrap()
    }
}

impl Link {
    pub async fn send(&self, cmd_seq: u64, body: core_msg::Body) {
        self.out
            .send(Ok(CoreMsg {
                cmd_seq,
                body: Some(body),
            }))
            .await
            .unwrap();
    }

    /// Reads one message off the stream, within `within`: a command ack
    /// into `acks`, any other into `held`.
    async fn pull(&mut self, within: Duration) -> Option<()> {
        let m = tokio::time::timeout(within, self.inbound.message())
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()?;
        if matches!(m.body, Some(Body::CmdAck(_))) {
            self.acks.push(m);
        } else {
            self.held.push_back(m);
        }
        Some(())
    }

    /// The next message that is not a command ack.
    pub async fn next(&mut self) -> Option<DaemonMsg> {
        while self.held.is_empty() {
            self.pull(WAIT).await?;
        }
        self.held.pop_front()
    }

    /// Waits for the ack of command `cmd_seq`. Other messages that arrive
    /// meanwhile stay queued for `next`.
    pub async fn ack(&mut self, cmd_seq: u64) -> DaemonMsg {
        loop {
            let acked = self
                .acks
                .iter()
                .find(|m| matches!(&m.body, Some(Body::CmdAck(c)) if c.cmd_seq == cmd_seq));
            if let Some(ack) = acked {
                return ack.clone();
            }
            assert!(
                self.pull(WAIT).await.is_some(),
                "command {cmd_seq} was not acked; acks: {:?}",
                shapes(&self.acks)
            );
        }
    }

    /// Every message up to and including the first that `stop` accepts.
    pub async fn until(&mut self, stop: impl Fn(&Body) -> bool) -> Vec<DaemonMsg> {
        let mut got = Vec::new();
        loop {
            let m = self
                .next()
                .await
                .unwrap_or_else(|| panic!("stream ended or stalled after {got:#?}"));
            let done = stop(m.body.as_ref().unwrap());
            got.push(m);
            if done {
                return got;
            }
        }
    }

    /// The messages, command acks apart, that arrive until the stream has
    /// been silent for `d`.
    pub async fn quiet_for(&mut self, d: Duration) -> Vec<DaemonMsg> {
        while self.pull(d).await.is_some() {}
        self.held.drain(..).collect()
    }
}

pub fn register_reply(epoch: u64) -> RegisterReply {
    RegisterReply {
        session_epoch: epoch,
        heartbeat_s: 3600,
        lease_ttl_s: 30,
        ..RegisterReply::default()
    }
}

// ---------- the host ----------

pub struct Host {
    pub dir: tempfile::TempDir,
    pub remote: PathBuf,
    pub base_sha: String,
    pub config: PathBuf,
}

pub fn git(dir: &Path, args: &[&str]) -> String {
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

impl Host {
    pub fn new(core: &Core) -> Self {
        let fake = format!(
            "[runtimes.fake]\nbin = \"{}\"\nslots = 2\n",
            env!("CARGO_BIN_EXE_fc-fake-runtime")
        );
        Self::with_config(core, &fake)
    }

    /// `extra` is appended to the daemon config: its `[runtimes.*]` and any
    /// other table.
    pub fn with_config(core: &Core, extra: &str) -> Self {
        Self::with_top_config(core, "", extra)
    }

    /// As `with_config`, with `top` among the config's top-level keys.
    pub fn with_top_config(core: &Core, top: &str, extra: &str) -> Self {
        // Without a command the probe runs the `claude` on `PATH`. No test
        // but one that names a runtime or a probe may start that, also when
        // the daemon under test is broken.
        let probe = if extra.contains("[probe]") || extra.contains("[runtimes.claude-cli]") {
            ""
        } else {
            "[probe]\ncommand = \"/bin/false\"\n"
        };
        let mut dir = tempfile::tempdir().unwrap();
        #[expect(
            clippy::print_stderr,
            reason = "the kept directory's path is for the person who asked to keep it"
        )]
        if std::env::var_os("FC_KEEP_TEST_DIRS").is_some() {
            dir.disable_cleanup(true);
            eprintln!("test dir {}", dir.path().display());
        }
        let remote = dir.path().join("remote.git");
        git(
            dir.path(),
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        let seed = dir.path().join("seed");
        git(
            dir.path(),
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
        std::fs::write(dir.path().join("ca.pem"), &core.ca_pem).unwrap();
        std::fs::write(dir.path().join("host.token"), "host-token-1\n").unwrap();
        let config = dir.path().join("daemon.toml");
        let p = |name: &str| dir.path().join(name).display().to_string();
        std::fs::write(
            &config,
            format!(
                r#"core_url = "https://localhost:{port}"
ca_cert = "{ca}"
host_id = "h-test"
host_token_file = "{token}"
tags = ["linux"]
state_dir = "{state}"
work_root = "{work}"
mirror_root = "{mirrors}"
max_jobs = 2
{top}
[resources]
cores = 4
ram_mb = 8192
disk_gb_free = 50
disk_gb_total = 100
{extra}
{probe}"#,
                port = core.port,
                ca = p("ca.pem"),
                token = p("host.token"),
                state = p("state"),
                work = p("work"),
                mirrors = p("mirrors"),
            ),
        )
        .unwrap();
        Self {
            dir,
            remote,
            base_sha,
            config,
        }
    }

    /// The tmux server of this host's usage probe, killed on drop.
    pub fn probe_tmux(&self) -> ProbeTmux<'_> {
        assert!(
            Command::new("tmux").arg("-V").output().is_ok(),
            "the usage probe needs tmux on PATH"
        );
        ProbeTmux(self)
    }

    pub fn spawn_daemon(&self, n: u32) -> Child {
        self.spawn_daemon_in(n, &[])
    }

    /// The daemon with `env` added to its environment.
    pub fn spawn_daemon_in(&self, n: u32, env: &[(&str, &Path)]) -> Child {
        let log = std::fs::File::create(self.dir.path().join(format!("daemon-{n}.log"))).unwrap();
        Command::new(env!("CARGO_BIN_EXE_factory-daemon"))
            .args(["run", "--config", &self.config.to_string_lossy()])
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap()
    }

    pub fn assign(&self, job: &str, task: &str, script: &Value) -> core_msg::Body {
        core_msg::Body::Assign(Assign {
            job_id: job.into(),
            attempt: 1,
            kind: "worker".into(),
            runtime: "fake".into(),
            model: "fake-model".into(),
            rendered_prompt: script.to_string(),
            result_schema_json: r#"{"type":"object"}"#.into(),
            worktree: Some(Worktree {
                repo: self.remote.display().to_string(),
                base_branch: "main".into(),
                branch: format!("task/{task}"),
                start_from_sha: String::new(),
                task_id: task.into(),
                judged_head: false,
                last_failure: String::new(),
                previous_verdict: String::new(),
                task_text: String::new(),
                ..Worktree::default()
            }),
            token: Some(TokenGrant {
                job_id: job.into(),
                attempt: 1,
                token: "ghs-secret-token".into(),
                expires_at: None,
            }),
            ..Assign::default()
        })
    }

    pub fn remote_head(&self, branch: &str) -> String {
        git(&self.remote, &["rev-parse", branch])
    }

    pub fn spawns(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("spawns.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

pub struct Daemon(pub Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        // The daemon may have exited already; either way it is gone after wait.
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

pub struct ProbeTmux<'a>(&'a Host);

impl Drop for ProbeTmux<'_> {
    fn drop(&mut self) {
        // The server may be gone already; there is nothing left to clean up then.
        Command::new("tmux")
            .arg("-S")
            .arg(self.0.dir.path().join("state/tmux.sock"))
            .arg("kill-server")
            .output()
            .ok();
    }
}

pub fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|s| s.split_whitespace().nth(2).is_none_or(|st| st != "Z"))
}

/// Polls `done` every 100 ms for up to `WAIT`.
pub async fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

/// Waits until process `pid` has gone; within 30 s.
pub async fn gone(pid: i32) {
    let deadline = std::time::Instant::now() + WAIT;
    while alive(pid) {
        assert!(
            std::time::Instant::now() < deadline,
            "process {pid} runs on"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub fn init(session: &str) -> Value {
    json!({"emit": {"type": "system", "subtype": "init", "session_id": session, "model": "fake-model", "tools": ["Bash"]}})
}

pub fn assistant(id: &str, tool: &str, tool_id: &str) -> Value {
    json!({"emit": {"type": "assistant", "message": {"id": id, "usage": {"input_tokens": 3, "output_tokens": 7,
        "cache_read_input_tokens": 100, "cache_creation_input_tokens": 20},
        "content": [{"type": "tool_use", "id": tool_id, "name": tool, "input": {}}]}}})
}

pub fn tool_result(tool_id: &str) -> Value {
    json!({"emit": {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": tool_id}]}}})
}

pub fn result(structured: &Value) -> Value {
    json!({"emit": {"type": "result", "subtype": "success", "num_turns": 1, "structured_output": structured,
        "usage": {"input_tokens": 3, "output_tokens": 50, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 20},
        "total_cost_usd": 0.01}})
}

/// Starts `J-88` of `T-88`, which hangs, and returns its worktree.
pub async fn hung_run(host: &Host, link: &mut Link) -> String {
    let script = json!({"steps": [init("sess-88"), {"hang": true}]});
    link.send(1, host.assign("J-88", "T-88", &script)).await;
    let msgs = link.until(|b| matches!(b, Body::RuntimeEvent(_))).await;
    let started = msgs.into_iter().find_map(|m| {
        if let Some(Body::Started(started)) = m.body {
            Some(started.worktree_path)
        } else {
            None
        }
    });
    started.expect("a Started")
}

pub fn is_terminal(b: &Body) -> bool {
    matches!(b, Body::Result(_) | Body::Death(_))
}

/// A short name per message, enough to read a sequence in a failure.
pub fn shape(m: &DaemonMsg) -> String {
    match m.body.as_ref().unwrap() {
        Body::CmdAck(c) => format!("cmd_ack {}", c.cmd_seq),
        Body::Accept(a) => format!("accept {}", a.job_id),
        Body::Started(s) => format!("started {}", s.job_id),
        Body::RuntimeEvent(e) => match e.kind.as_ref().unwrap() {
            Kind::Init(i) => format!("init {}", i.session_ref),
            Kind::Turn(t) => format!("turn {} ctx {}", t.turn_no, t.context_tokens),
            Kind::ToolUse(t) => format!("tool_use {} {}", t.tool, t.tool_use_id),
            Kind::ToolResult(t) => format!("tool_result {}", t.tool_use_id),
            Kind::ResultResume(r) => format!("result_resume {:?}", r.errors),
            other @ (Kind::LimitError(_) | Kind::ApiError(_) | Kind::DirectiveDelivered(_)) => {
                format!("{other:?}")
            }
        },
        Body::UsageSample(u) => format!("usage {} {}", u.five_h_pct, u.seven_d_pct),
        Body::Result(r) => format!("result {}", r.job_id),
        Body::Death(d) => format!("death {} {:?}", d.job_id, d.cause()),
        other @ (Body::Reject(_)
        | Body::ResourceSample(_)
        | Body::BriefUpdate(_)
        | Body::Heartbeat(_)
        | Body::TokenRequest(_)
        | Body::Attachment(_)
        | Body::CleanupDone(_)
        | Body::UsageProbe(_)) => format!("{other:?}"),
    }
}

pub fn shapes(ms: &[DaemonMsg]) -> Vec<String> {
    ms.iter().map(shape).collect()
}

/// The answer of a web server that asks for a login.
pub const LOG_IN: &str = "HTTP/1.1 401 Unauthorized\r\n\
    WWW-Authenticate: Basic realm=\"r\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// A web server that takes every request and gives `reply` to each, or no
/// answer at all. Returns the URL of a repository on it, and the requests.
///
/// The URL is new in every run. Tests look for their git processes by it, and
/// the system gives out a port again that a process left over from an earlier
/// run still names.
pub fn web_remote(reply: Option<&'static str>) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let started = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let url = format!(
        "http://{}/{}-{started}/api.git",
        server.local_addr().unwrap(),
        std::process::id()
    );
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = requests.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut request = String::new();
            let mut lines = BufReader::new(stream.try_clone().unwrap());
            while lines.read_line(&mut request).unwrap() > 2 {}
            seen.lock().unwrap().push(request);
            match reply {
                Some(reply) => stream.write_all(reply.as_bytes()).unwrap(),
                None => held.push(stream),
            }
        }
    });
    (url, requests)
}

/// The folder in which the real `claude` keeps the transcripts and the
/// auto-memory of the project at `path`: the path with a dash for every
/// character that is no letter and no digit.
fn claude_project(path: &Path) -> PathBuf {
    let name: String = path
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    PathBuf::from(std::env::var_os("HOME").unwrap())
        .join(".claude/projects")
        .join(name)
}

/// The text of the auto-memory that `plant_auto_memory` writes.
pub const PLANTED: &str = "QUOKKA-3307";

/// The auto-memory of a project of a test, removed on drop.
pub struct PlantedMemory(PathBuf);

/// Gives the project at `path` an auto-memory, as an earlier session of the
/// user would have left it. `claude` keeps one per repository, and per
/// folder outside of one.
pub fn plant_auto_memory(path: &Path) -> PlantedMemory {
    let dir = claude_project(path).join("memory");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("MEMORY.md"), format!("- {PLANTED}\n")).unwrap();
    PlantedMemory(dir)
}

impl Drop for PlantedMemory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// What the one transcript of the real `claude` in `cwd` says of the
/// context, by name and never by content: each instruction or memory file,
/// each entry about the session, each MCP server with instructions, and the
/// planted memory if its text is there. The format is `claude`'s own and
/// undocumented (seen in 2.1.355).
pub fn context_sources(cwd: &Path) -> Vec<String> {
    let transcripts: Vec<PathBuf> = std::fs::read_dir(claude_project(cwd))
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|f| f.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    let [transcript] = &transcripts[..] else {
        panic!("one transcript was due: {transcripts:?}")
    };
    let text = std::fs::read_to_string(transcript).unwrap();
    let mut sources = Vec::new();
    for line in text.lines() {
        let entry: Value = serde_json::from_str(line).unwrap();
        let part = |path: &str| entry.pointer(&format!("/attachment/{path}"));
        match part("type").and_then(Value::as_str) {
            Some("instructions") => sources.extend(
                part("files")
                    .and_then(Value::as_array)
                    .unwrap()
                    .iter()
                    .map(|f| format!("file {:?}", f.get("type"))),
            ),
            Some("session_context") => sources.extend(
                part("context")
                    .and_then(Value::as_object)
                    .unwrap()
                    .keys()
                    .map(|k| format!("session {k}")),
            ),
            Some("mcp_instructions_delta") => {
                sources.push(format!("mcp {:?}", part("addedNames")));
            }
            _ => {}
        }
    }
    if text.contains(PLANTED) {
        sources.push("the planted memory".to_owned());
    }
    sources.sort();
    sources.dedup();
    sources
}
