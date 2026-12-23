//! The `core` CLI against a scripted Operator server over TLS: the request
//! each command sends, the text it prints, and the binary's key line, token
//! sources and failures.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::{Operator, OperatorServer};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};
use tonic::transport::{Identity, Server, ServerTlsConfig};
use tonic::{Request, Response, Status};

const TOKEN: &str = "fco_test";

/// What the server received: the bearer and the request, as debug text.
type Received = Arc<Mutex<Vec<(String, String)>>>;

/// Answers each command with fixed numbers; `duplicate` marks every answer
/// a duplicate, and `fail` refuses every call.
#[derive(Clone)]
struct Scripted {
    received: Received,
    duplicate: bool,
    fail: bool,
    status: pb::StatusReply,
}

impl Scripted {
    fn take<T: std::fmt::Debug>(&self, request: Request<T>) -> Result<(), Status> {
        let bearer = request
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        self.received
            .lock()
            .unwrap()
            .push((bearer, format!("{:?}", request.into_inner())));
        if self.fail {
            return Err(Status::failed_precondition(
                "acme/other is not an enrolled repo",
            ));
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl Operator for Scripted {
    async fn repo_add(
        &self,
        request: Request<pb::RepoAddRequest>,
    ) -> Result<Response<pb::RepoAddReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::RepoAddReply {
            event_seq: 7,
            duplicate: self.duplicate,
        }))
    }

    async fn host_add(
        &self,
        request: Request<pb::HostAddRequest>,
    ) -> Result<Response<pb::HostAddReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::HostAddReply {
            event_seq: 8,
            duplicate: self.duplicate,
            host_id: "work-1".into(),
            enrolment_token: if self.duplicate {
                String::new()
            } else {
                "fch_abc".into()
            },
        }))
    }

    async fn task_add(
        &self,
        request: Request<pb::TaskAddRequest>,
    ) -> Result<Response<pb::TaskAddReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::TaskAddReply {
            event_seq: 9,
            duplicate: self.duplicate,
            task_id: "T-3".into(),
        }))
    }

    async fn task_unstick(
        &self,
        request: Request<pb::TaskUnstickRequest>,
    ) -> Result<Response<pb::TaskUnstickReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::TaskUnstickReply {
            event_seq: 10,
            duplicate: self.duplicate,
        }))
    }

    async fn task_drop(
        &self,
        request: Request<pb::TaskDropRequest>,
    ) -> Result<Response<pb::TaskDropReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::TaskDropReply {
            event_seq: 12,
            duplicate: self.duplicate,
        }))
    }

    async fn task_remove_dep(
        &self,
        request: Request<pb::TaskRemoveDepRequest>,
    ) -> Result<Response<pb::TaskRemoveDepReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::TaskRemoveDepReply {
            event_seq: 13,
            duplicate: self.duplicate,
        }))
    }

    async fn effect_retry(
        &self,
        request: Request<pb::EffectRetryRequest>,
    ) -> Result<Response<pb::EffectRetryReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::EffectRetryReply {
            event_seq: 11,
            duplicate: self.duplicate,
        }))
    }

    async fn status(
        &self,
        request: Request<pb::StatusRequest>,
    ) -> Result<Response<pb::StatusReply>, Status> {
        self.take(request)?;
        Ok(Response::new(self.status.clone()))
    }
}

struct Core {
    dir: tempfile::TempDir,
    endpoint: String,
    received: Received,
}

impl Core {
    fn ca(&self) -> PathBuf {
        self.dir.path().join("ca.pem")
    }

    fn token_file(&self) -> PathBuf {
        self.dir.path().join("operator.token")
    }

    /// Runs the CLI as a library with the endpoint, CA and token file.
    async fn cli(&self, args: &[&str]) -> Result<String, String> {
        self.cli_trusting(&self.ca(), args).await
    }

    async fn cli_trusting(&self, ca: &Path, args: &[&str]) -> Result<String, String> {
        let token_file = self.token_file();
        let mut line = vec![
            "core",
            "--endpoint",
            &self.endpoint,
            "--ca",
            ca.to_str().unwrap(),
            "--token-file",
            token_file.to_str().unwrap(),
        ];
        line.extend_from_slice(args);
        let cli = <fc_cli::Cli as clap::Parser>::try_parse_from(line).map_err(|e| e.to_string())?;
        fc_cli::run(cli).await.map_err(|e| e.to_string())
    }

    /// The requests received, as debug text, each with its bearer checked.
    fn requests(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .map(|(bearer, request)| {
                assert_eq!(bearer, &format!("Bearer {TOKEN}"));
                request.clone()
            })
            .collect()
    }
}

/// A development CA and a server certificate for `localhost` and
/// `127.0.0.1` signed by it, as the core makes them.
fn identity(dir: &Path) -> Identity {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".into(), "127.0.0.1".into()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
    Identity::from_pem(cert.pem(), key.serialize_pem())
}

async fn serve_with(duplicate: bool, fail: bool, status: pb::StatusReply, host: &str) -> Core {
    fc_github::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("operator.token"), format!("{TOKEN}\n")).unwrap();
    let identity = identity(dir.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Received::default();
    let scripted = Scripted {
        received: received.clone(),
        duplicate,
        fail,
        status,
    };
    let server = Server::builder()
        .tls_config(ServerTlsConfig::new().identity(identity))
        .unwrap()
        .add_service(OperatorServer::new(scripted))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener));
    tokio::spawn(server);
    Core {
        dir,
        endpoint: format!("https://{host}:{port}"),
        received,
    }
}

async fn serve() -> Core {
    serve_with(false, false, pb::StatusReply::default(), "127.0.0.1").await
}

#[tokio::test]
async fn repo_add_sends_the_repo_and_prints_its_event() {
    let core = serve().await;
    let out = core
        .cli(&[
            "--idem-key",
            "k1",
            "repo",
            "add",
            "acme/widgets",
            "--integration-branch",
            "main",
            "--installation-id",
            "77",
            "--spec-paths",
            "docs/a.md,docs/b.md",
        ])
        .await;
    assert_eq!(out.unwrap(), "enrolled acme/widgets as event 7\n");
    assert_eq!(
        core.requests(),
        [format!(
            "{:?}",
            pb::RepoAddRequest {
                idempotency_key: "k1".into(),
                repo: "acme/widgets".into(),
                integration_branch: "main".into(),
                installation_id: Some(77),
                spec_paths: vec!["docs/a.md".into(), "docs/b.md".into()],
            }
        )]
    );
}

#[tokio::test]
async fn effect_retry_sends_the_reason_and_prints_its_event() {
    let core = serve().await;

    let out = core
        .cli(&[
            "--idem-key",
            "k9",
            "effect",
            "retry",
            "--reason",
            "the token has the scope now",
        ])
        .await;

    assert_eq!(
        out.unwrap(),
        "every given-up effect is tried again as event 11\n"
    );
    assert_eq!(
        core.requests(),
        [format!(
            "{:?}",
            pb::EffectRetryRequest {
                idempotency_key: "k9".into(),
                reason: "the token has the scope now".into(),
            }
        )]
    );
}

#[tokio::test]
async fn host_add_sends_the_host_and_prints_its_token_once() {
    let core = serve().await;
    let out = core
        .cli(&[
            "--idem-key",
            "k2",
            "host",
            "add",
            "work-1",
            "--tags",
            "linux,gpu",
            "--load-ceiling-pct",
            "70",
            "--max-jobs",
            "2",
            "--usage-probe",
            "sub",
        ])
        .await;
    assert_eq!(
        out.unwrap(),
        "enrolled host work-1 as event 8\ntoken (shown once): fch_abc\n"
    );
    let bare = core
        .cli(&["--idem-key", "k3", "host", "add", "work-2"])
        .await;
    assert_eq!(
        bare.unwrap(),
        "enrolled host work-1 as event 8\ntoken (shown once): fch_abc\n"
    );
    assert_eq!(
        core.requests(),
        [
            format!(
                "{:?}",
                pb::HostAddRequest {
                    idempotency_key: "k2".into(),
                    name: "work-1".into(),
                    tags: vec!["linux".into(), "gpu".into()],
                    load_ceiling_pct: Some(70),
                    max_jobs: Some(2),
                    usage_probe_pool: "sub".into(),
                }
            ),
            format!(
                "{:?}",
                pb::HostAddRequest {
                    idempotency_key: "k3".into(),
                    name: "work-2".into(),
                    tags: Vec::new(),
                    load_ceiling_pct: None,
                    max_jobs: None,
                    usage_probe_pool: String::new(),
                }
            ),
        ]
    );
}

#[tokio::test]
async fn task_add_sends_the_lane_and_the_text_file() {
    let core = serve().await;
    let text = core.dir.path().join("task.md");
    std::fs::write(&text, "Serve GET /health.\n").unwrap();
    let common = [
        "task",
        "add",
        "--repo",
        "acme/widgets",
        "--title",
        "add a health endpoint",
        "--priority",
        "P1",
        "--footprint-files",
        "src/**,tests/**",
        "--footprint-area",
        "api",
    ];
    let mut on_goal = vec!["--idem-key", "k4"];
    on_goal.extend(common);
    on_goal.extend([
        "--goal",
        "g-1",
        "--tags",
        "linux",
        "--deps",
        "T-1,T-2",
        "--text-file",
        text.to_str().unwrap(),
    ]);
    assert_eq!(
        core.cli(&on_goal).await.unwrap(),
        "created T-3 as event 9\n"
    );
    let mut maintenance = vec!["--idem-key", "k5"];
    maintenance.extend(common);
    maintenance.extend(["--maintenance", "--kind", "investigator"]);
    assert_eq!(
        core.cli(&maintenance).await.unwrap(),
        "created T-3 as event 9\n"
    );
    let request = |key: &str, lane, tags: &[&str], deps: &[&str], kind: &str, text: &str| {
        format!(
            "{:?}",
            pb::TaskAddRequest {
                idempotency_key: key.into(),
                repo: "acme/widgets".into(),
                title: "add a health endpoint".into(),
                kind: kind.into(),
                lane: Some(lane),
                priority: "P1".into(),
                footprint_files: vec!["src/**".into(), "tests/**".into()],
                footprint_area: "api".into(),
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                deps: deps.iter().map(|d| (*d).to_owned()).collect(),
                text: text.into(),
            }
        )
    };
    assert_eq!(
        core.requests(),
        [
            request(
                "k4",
                pb::task_add_request::Lane::Goal("g-1".into()),
                &["linux"],
                &["T-1", "T-2"],
                "worker",
                "Serve GET /health.\n"
            ),
            request(
                "k5",
                pb::task_add_request::Lane::Maintenance(true),
                &[],
                &[],
                "investigator",
                ""
            ),
        ]
    );
}

#[tokio::test]
async fn task_add_needs_a_lane_and_a_readable_text_file() {
    let core = serve().await;
    let no_lane = core
        .cli(&[
            "task",
            "add",
            "--repo",
            "r/r",
            "--title",
            "t",
            "--priority",
            "P1",
            "--footprint-area",
            "a",
        ])
        .await
        .unwrap_err();
    assert!(
        no_lane.contains("the following required arguments were not provided"),
        "{no_lane}"
    );
    let unreadable = core
        .cli(&[
            "task",
            "add",
            "--repo",
            "r/r",
            "--title",
            "t",
            "--priority",
            "P1",
            "--footprint-area",
            "a",
            "--maintenance",
            "--text-file",
            "/nonexistent/task.md",
        ])
        .await;
    assert_eq!(
        unreadable,
        Err("No such file or directory (os error 2)".into())
    );
    assert_eq!(core.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn task_unstick_sends_the_reason_and_prints_its_event() {
    let core = serve().await;
    let out = core
        .cli(&[
            "--idem-key",
            "k6",
            "task",
            "unstick",
            "T-3",
            "--reason",
            "the flake is fixed",
        ])
        .await;
    assert_eq!(out.unwrap(), "unstuck T-3 as event 10\n");
    assert_eq!(
        core.requests(),
        [format!(
            "{:?}",
            pb::TaskUnstickRequest {
                idempotency_key: "k6".into(),
                task_id: "T-3".into(),
                reason: "the flake is fixed".into(),
            }
        )]
    );
}

#[tokio::test]
async fn task_drop_sends_the_reason_and_prints_its_event() {
    let core = serve().await;
    let line = ["--idem-key", "k7", "task", "drop", "T-3"];
    let with_reason = [&line[..], &["--reason", "not needed"]].concat();
    let out = core.cli(&with_reason).await;
    assert_eq!(out.unwrap(), "dropped T-3 as event 12\n");
    let no_reason = core.cli(&line).await.unwrap_err();
    assert!(no_reason.contains("--reason <REASON>"), "{no_reason}");
    let request = pb::TaskDropRequest {
        idempotency_key: "k7".into(),
        task_id: "T-3".into(),
        reason: "not needed".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn a_reason_may_start_with_a_hyphen() {
    let core = serve().await;
    for command in [
        &["task", "drop", "T-3"][..],
        &["task", "unstick", "T-3"],
        &["effect", "retry"],
    ] {
        let line = [command, &["--reason", "- not needed"]].concat();
        core.cli(&line).await.unwrap();
    }
    let sent = core.requests();
    let with_it = |request: &&String| request.contains(r#"reason: "- not needed""#);
    assert_eq!(sent.iter().filter(with_it).count(), 3, "{sent:?}");
}

#[tokio::test]
async fn task_remove_dep_names_both_tasks_and_prints_its_event() {
    let core = serve().await;
    let out = core
        .cli(&["--idem-key", "k8", "task", "remove-dep", "T-3", "T-2"])
        .await;
    assert_eq!(out.unwrap(), "removed the dep of T-3 on T-2 as event 13\n");
    let request = pb::TaskRemoveDepRequest {
        idempotency_key: "k8".into(),
        task_id: "T-3".into(),
        dep: "T-2".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn a_retried_command_says_it_was_recorded_before() {
    let core = serve_with(true, false, pb::StatusReply::default(), "localhost").await;
    let retried = |args: &'static [&'static str]| {
        let core = &core;
        async move {
            let mut line = vec!["--idem-key", "k1"];
            line.extend(args);
            core.cli(&line).await.unwrap()
        }
    };
    assert_eq!(
        [
            retried(&[
                "repo",
                "add",
                "acme/widgets",
                "--integration-branch",
                "main"
            ])
            .await,
            retried(&["host", "add", "work-1"]).await,
            retried(&[
                "task",
                "add",
                "--repo",
                "r/r",
                "--title",
                "t",
                "--priority",
                "P1",
                "--footprint-area",
                "a",
                "--maintenance"
            ])
            .await,
            retried(&["task", "unstick", "T-3", "--reason", "r"]).await,
            retried(&["task", "drop", "T-3", "--reason", "r"]).await,
            retried(&["task", "remove-dep", "T-3", "T-2"]).await,
        ],
        [
            "enrolled acme/widgets as event 7 (already recorded under this key)\n",
            "host work-1 was enrolled by this key before; its token was shown then\n",
            "created T-3 as event 9 (already recorded under this key)\n",
            "unstuck T-3 as event 10 (already recorded under this key)\n",
            "dropped T-3 as event 12 (already recorded under this key)\n",
            "removed the dep of T-3 on T-2 as event 13 (already recorded under this key)\n",
        ]
    );
}

fn status_reply() -> pb::StatusReply {
    pb::StatusReply {
        last_event_seq: 104,
        tasks: vec![
            pb::TaskStatus {
                task_id: "T-1".into(),
                title: "blocked one".into(),
                priority: "P2".into(),
                state: "blocked".into(),
                blocked_reason: "relaunch-cap".into(),
                wait: String::new(),
                current_job: "J-14".into(),
                attempt: 3,
                attempt_state: "dead".into(),
                host_id: "work-1".into(),
                counted_deaths: 3,
                prs: Vec::new(),
                drop_reason: String::new(),
            },
            pb::TaskStatus {
                task_id: "T-2".into(),
                title: "landing".into(),
                priority: "P0".into(),
                state: "running".into(),
                prs: vec![
                    pb::PrStatus {
                        repo: "acme/widgets".into(),
                        number: 12,
                        landing_state: "armed".into(),
                        head_sha: "abc".into(),
                        review_held_by: String::new(),
                    },
                    pb::PrStatus {
                        repo: "acme/gadgets".into(),
                        number: 3,
                        landing_state: "open".into(),
                        head_sha: "def".into(),
                        review_held_by: "acme/gadgets#4 (V-2 block)".into(),
                    },
                ],
                ..pb::TaskStatus::default()
            },
            pb::TaskStatus {
                task_id: "T-3".into(),
                title: "waiting".into(),
                priority: "P1".into(),
                state: "queued".into(),
                wait: "waits for T-2".into(),
                ..pb::TaskStatus::default()
            },
            pb::TaskStatus {
                task_id: "T-4".into(),
                title: "given up".into(),
                priority: "P3".into(),
                state: "dropped".into(),
                drop_reason: "nobody needs it".into(),
                ..pb::TaskStatus::default()
            },
        ],
        jobs: vec![
            pb::JobStatus {
                job_id: "J-20".into(),
                kind: "review".into(),
                subject: "acme/widgets#12 at abc".into(),
                priority: "P1".into(),
                wait: "backoff until 7 ms".into(),
                attempt: 1,
                attempt_state: "dead".into(),
                host_id: "work-1".into(),
                counted_deaths: 1,
            },
            pb::JobStatus {
                job_id: "J-21".into(),
                kind: "review".into(),
                subject: "acme/gadgets#3 at def".into(),
                priority: "P0".into(),
                ..pb::JobStatus::default()
            },
        ],
        hosts: vec![pb::HostStatus {
            host_id: "work-1".into(),
            name: "work-1".into(),
            state: "online".into(),
            live_attempts: 1,
        }],
        pools: vec![pb::PoolStatus {
            pool: "sub".into(),
            state: "ok".into(),
            five_h_pct: 12.5,
            seven_d_pct: 75.0,
        }],
        alerts: vec![pb::AlertStatus {
            kind: "relaunch-cap".into(),
            subject: r#"{"kind":"task","task_id":"T-1"}"#.into(),
            detail: "J-14: 3 counted deaths".into(),
        }],
    }
}

#[tokio::test]
async fn status_prints_one_line_per_task_job_host_pool_and_alert() {
    let core = serve_with(false, false, status_reply(), "localhost").await;
    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        "last event 104\n\
         task T-1 [P2] blocked blocked one blocked: relaunch-cap | J-14/3 dead on work-1 (3 counted deaths)\n\
         task T-2 [P0] running landing | acme/widgets#12 armed at abc | acme/gadgets#3 open at def, review held by acme/gadgets#4 (V-2 block)\n\
         task T-3 [P1] queued waiting held: waits for T-2\n\
         task T-4 [P3] dropped given up reason: nobody needs it\n\
         job J-20 [P1] review acme/widgets#12 at abc held: backoff until 7 ms | J-20/1 dead on work-1 (1 counted deaths)\n\
         job J-21 [P0] review acme/gadgets#3 at def\n\
         host work-1 online (1 live attempts)\n\
         pool sub ok 5h 12.5% 7d 75%\n\
         alert relaunch-cap {\"kind\":\"task\",\"task_id\":\"T-1\"} J-14: 3 counted deaths\n"
    );
    assert_eq!(core.requests(), ["StatusRequest".to_owned()]);
}

#[tokio::test]
async fn status_escapes_the_control_characters_of_every_text() {
    let x = |name: &str| format!("{name}\n\u{1b}é");
    let reply = pb::StatusReply {
        last_event_seq: 1,
        tasks: vec![pb::TaskStatus {
            task_id: x("id"),
            title: x("title"),
            priority: x("prio"),
            state: x("state"),
            blocked_reason: x("reason"),
            wait: x("wait"),
            current_job: x("job"),
            attempt: 1,
            attempt_state: x("dead"),
            host_id: x("host"),
            counted_deaths: 0,
            prs: vec![pb::PrStatus {
                repo: x("repo"),
                number: 1,
                landing_state: x("open"),
                head_sha: x("sha"),
                review_held_by: x("held"),
            }],
            drop_reason: x("drop"),
        }],
        jobs: vec![pb::JobStatus {
            job_id: x("id"),
            kind: x("kind"),
            subject: x("subject"),
            priority: x("prio"),
            wait: x("wait"),
            attempt: 1,
            attempt_state: x("dead"),
            host_id: x("host"),
            counted_deaths: 0,
        }],
        hosts: vec![pb::HostStatus {
            host_id: x("id"),
            name: x("name"),
            state: x("state"),
            live_attempts: 0,
        }],
        pools: vec![pb::PoolStatus {
            pool: x("id"),
            state: x("state"),
            five_h_pct: 1.0,
            seven_d_pct: 2.0,
        }],
        alerts: vec![pb::AlertStatus {
            kind: x("kind"),
            subject: x("subject"),
            detail: x("detail"),
        }],
    };
    let core = serve_with(false, false, reply, "localhost").await;

    // `~` stands for the escaped newline and escape character, and the `é`.
    let expected = "last event 1\n\
         task id~ [prio~] state~ title~ blocked: reason~ held: wait~ reason: drop~ | job~/1 dead~ on host~ (0 counted deaths) | repo~#1 open~ at sha~, review held by held~\n\
         job id~ [prio~] kind~ subject~ held: wait~ | id~/1 dead~ on host~ (0 counted deaths)\n\
         host id~ state~ (0 live attempts)\n\
         pool id~ state~ 5h 1% 7d 2%\n\
         alert kind~ subject~ detail~\n"
        .replace('~', r"\n\u{1b}é");
    assert_eq!(core.cli(&["status"]).await.unwrap(), expected);
}

#[tokio::test]
async fn a_refused_command_and_an_unreadable_ca_are_errors() {
    let refusing = serve_with(false, true, pb::StatusReply::default(), "127.0.0.1").await;
    let refused = refusing
        .cli(&[
            "--idem-key",
            "k",
            "repo",
            "add",
            "acme/other",
            "--integration-branch",
            "main",
        ])
        .await
        .unwrap_err();
    assert!(
        refused.contains("acme/other is not an enrolled repo"),
        "{refused}"
    );
    let missing_ca = refusing
        .cli_trusting(Path::new("/nonexistent/ca.pem"), &["status"])
        .await;
    assert_eq!(
        missing_ca,
        Err("No such file or directory (os error 2)".into())
    );
}

/// Runs the `core` binary against `core`, with `env` set.
fn binary(core: &Core, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_core"));
    command
        .env_remove("FC_OPERATOR_TOKEN")
        .env_remove("FC_OPERATOR_TOKEN_FILE")
        .env("FC_ENDPOINT", &core.endpoint)
        .env("FC_CA", core.ca())
        .args(args)
        .envs(env.iter().copied());
    command.output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_prints_a_fresh_key_for_a_command_and_takes_the_token_from_the_env() {
    let core = serve().await;
    let out = tokio::task::block_in_place(|| {
        binary(
            &core,
            &[
                "repo",
                "add",
                "acme/widgets",
                "--integration-branch",
                "main",
            ],
            &[("FC_OPERATOR_TOKEN", TOKEN)],
        )
    });
    let stderr = text(&out.stderr);
    let key = stderr
        .strip_prefix("idempotency key: ")
        .and_then(|rest| rest.split_once(' '))
        .map(|(key, _)| key.to_owned())
        .expect("the key line");
    assert_eq!(
        (
            out.status.code(),
            text(&out.stdout),
            stderr.clone(),
            key.len(),
            key.chars().all(|c| c.is_ascii_hexdigit()),
        ),
        (
            Some(0),
            "enrolled acme/widgets as event 7\n".into(),
            format!("idempotency key: {key} (retry with --idem-key {key})\n"),
            32,
            true,
        )
    );
    assert!(core.requests()[0].contains(&format!("idempotency_key: \"{key}\"")));
    let other = tokio::task::block_in_place(|| {
        binary(
            &core,
            &[
                "repo",
                "add",
                "acme/widgets",
                "--integration-branch",
                "main",
            ],
            &[("FC_OPERATOR_TOKEN", TOKEN)],
        )
    });
    assert_ne!(text(&other.stderr), stderr);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_prints_no_key_for_status_and_reads_the_token_file_from_the_env() {
    let core = serve_with(false, false, pb::StatusReply::default(), "localhost").await;
    let token_file = core.token_file();
    let out = tokio::task::block_in_place(|| {
        binary(
            &core,
            &["status"],
            &[("FC_OPERATOR_TOKEN_FILE", token_file.to_str().unwrap())],
        )
    });
    assert_eq!(
        (out.status.code(), text(&out.stdout), text(&out.stderr)),
        (Some(0), "last event 0\n".into(), String::new())
    );
    assert_eq!(core.requests(), ["StatusRequest".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_fails_without_a_token() {
    let core = serve().await;
    let out = tokio::task::block_in_place(|| binary(&core, &["status"], &[]));
    assert_eq!(
        (out.status.code(), text(&out.stdout), text(&out.stderr)),
        (
            Some(1),
            String::new(),
            "core: set FC_OPERATOR_TOKEN or --token-file to an operator token\n".into()
        )
    );
}

#[tokio::test]
async fn a_unix_socket_endpoint_is_refused_for_tls() {
    let cli = <fc_cli::Cli as clap::Parser>::try_parse_from([
        "core",
        "--endpoint",
        "unix:/tmp/core.sock",
        "status",
    ])
    .unwrap();
    assert_eq!(
        fc_cli::run(cli).await.map_err(|e| e.to_string()),
        Err("cannot apply TLS config for unix domain socket".into())
    );
}
