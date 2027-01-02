//! The `core` CLI against a scripted Operator server over TLS: the request
//! each command sends, the text it prints, and the binary's key line, token
//! sources and failures.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_proto::operator::v1 as pb;
use fc_proto::operator::v1::operator_server::{Operator, OperatorServer};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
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
    queue: pb::QueueReply,
    judgment: pb::JudgmentShowReply,
    page: pb::DecisionPage,
    link: pb::PageLinkReply,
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

    fn goes_on(&self) -> String {
        let goes_on = if self.duplicate { "T-9 goes on" } else { "" };
        goes_on.to_owned()
    }
}

#[tonic::async_trait]
impl Operator for Scripted {
    async fn repo_add(
        &self,
        request: Request<pb::RepoAddRequest>,
    ) -> Result<Response<pb::RepoAddReply>, Status> {
        let silent = request.get_ref().repo == "acme/silent";
        self.take(request)?;
        if silent {
            std::future::pending::<()>().await;
        }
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
            stopped_by: if self.duplicate {
                "area=ui STOP until 2026-12-24T17:00:00Z".into()
            } else {
                String::new()
            },
        }))
    }

    async fn task_drop(
        &self,
        request: Request<pb::TaskDropRequest>,
    ) -> Result<Response<pb::TaskDropReply>, Status> {
        let repairs = request.get_ref().task_id == "T-5";
        self.take(request)?;
        Ok(Response::new(pb::TaskDropReply {
            event_seq: 12,
            duplicate: self.duplicate,
            closes: if self.duplicate {
                vec!["acme/widgets#7".into(), "acme/widgets#8".into()]
            } else {
                Vec::new()
            },
            unrepaired: if repairs {
                "acme/widgets#7".into()
            } else {
                String::new()
            },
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

    async fn task_set_priority(
        &self,
        request: Request<pb::TaskSetPriorityRequest>,
    ) -> Result<Response<pb::TaskSetPriorityReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::TaskSetPriorityReply {
            event_seq: 16,
            duplicate: self.duplicate,
            from: "P3".into(),
            to: "P1".into(),
            standing: "it is number 1 of 2 in the queue: no host has a slot".into(),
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

    async fn decision_answer(
        &self,
        request: Request<pb::DecisionAnswerRequest>,
    ) -> Result<Response<pb::DecisionAnswerReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionAnswerReply {
            event_seq: 17,
            duplicate: self.duplicate,
            option: "\"keep the files\"".into(),
            goes_on: self.goes_on(),
        }))
    }

    async fn decision_steer(
        &self,
        request: Request<pb::DecisionSteerRequest>,
    ) -> Result<Response<pb::DecisionSteerReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionSteerReply {
            event_seq: 23,
            duplicate: self.duplicate,
            task_id: "T-9".into(),
            standing: "It is held until T-9 has ended".into(),
        }))
    }

    async fn decision_defer(
        &self,
        request: Request<pb::DecisionDeferRequest>,
    ) -> Result<Response<pb::DecisionDeferReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionDeferReply {
            event_seq: 24,
            duplicate: self.duplicate,
            standing: "It is held until T-7 has ended".into(),
        }))
    }

    async fn decision_mark_fundamental(
        &self,
        request: Request<pb::DecisionMarkRequest>,
    ) -> Result<Response<pb::DecisionMarkReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionMarkReply {
            event_seq: 19,
            duplicate: self.duplicate,
            standing: "It is open".into(),
        }))
    }

    async fn decision_mark_irreversible(
        &self,
        request: Request<pb::DecisionMarkRequest>,
    ) -> Result<Response<pb::DecisionMarkReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionMarkReply {
            event_seq: 20,
            duplicate: self.duplicate,
            standing: "It is raised".into(),
        }))
    }

    async fn decision_redraft(
        &self,
        request: Request<pb::DecisionRedraftRequest>,
    ) -> Result<Response<pb::DecisionRedraftReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionRedraftReply {
            event_seq: 21,
            duplicate: self.duplicate,
            draft_no: 2,
            job_id: "J-41".into(),
            standing: "It is open".into(),
        }))
    }

    async fn judgment_flag(
        &self,
        request: Request<pb::JudgmentFlagRequest>,
    ) -> Result<Response<pb::JudgmentFlagReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::JudgmentFlagReply {
            event_seq: 22,
            duplicate: self.duplicate,
        }))
    }

    async fn decision_withdraw(
        &self,
        request: Request<pb::DecisionWithdrawRequest>,
    ) -> Result<Response<pb::DecisionWithdrawReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::DecisionWithdrawReply {
            event_seq: 18,
            duplicate: self.duplicate,
            goes_on: self.goes_on(),
        }))
    }

    async fn stop_set(
        &self,
        request: Request<pb::StopSetRequest>,
    ) -> Result<Response<pb::StopSetReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::StopSetReply {
            event_seq: 14,
            duplicate: self.duplicate,
            scope: "hard".into(),
            until: "2026-12-24T17:00:00Z".into(),
            effect: "nothing new starts".into(),
        }))
    }

    async fn stop_clear(
        &self,
        request: Request<pb::StopClearRequest>,
    ) -> Result<Response<pb::StopClearReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::StopClearReply {
            event_seq: 15,
            duplicate: self.duplicate,
            newer: if self.duplicate {
                "a newer hard STOP is on".into()
            } else {
                String::new()
            },
        }))
    }

    async fn surgery_open(
        &self,
        request: Request<pb::SurgeryOpenRequest>,
    ) -> Result<Response<pb::SurgeryOpenReply>, Status> {
        // The bug of the crash loop 1 has ended, and that of any other is open.
        let before = |at: &i64| pb::RepairedBefore {
            crash_loop: *at,
            surgery_id: "S-1".into(),
            bug_task: if *at == 1 { "T-3" } else { "T-4" }.into(),
            bug_ended: *at == 1,
        };
        let repaired_before = request.get_ref().crash_loops.iter().map(before).collect();
        self.take(request)?;
        Ok(Response::new(pb::SurgeryOpenReply {
            event_seq: 14,
            duplicate: self.duplicate,
            surgery_id: "S-2".into(),
            bug_task: "T-8".into(),
            repaired_before,
        }))
    }

    async fn surgery_close(
        &self,
        request: Request<pb::SurgeryCloseRequest>,
    ) -> Result<Response<pb::SurgeryCloseReply>, Status> {
        let took_back = request.get_ref().outcome == "escalated";
        self.take(request)?;
        let tasks = if took_back { &["T-3", "T-5"][..] } else { &[] };
        Ok(Response::new(pb::SurgeryCloseReply {
            event_seq: 15,
            duplicate: self.duplicate,
            taken_back: tasks.iter().map(ToString::to_string).collect(),
        }))
    }

    async fn attempt_kill(
        &self,
        request: Request<pb::AttemptKillRequest>,
    ) -> Result<Response<pb::AttemptKillReply>, Status> {
        let was_sent = request.get_ref().attempt != "J-5/1";
        self.take(request)?;
        Ok(Response::new(pb::AttemptKillReply {
            event_seq: 16,
            duplicate: self.duplicate,
            told: if was_sent { "h1" } else { "" }.into(),
        }))
    }

    async fn host_revoke(
        &self,
        request: Request<pb::HostRevokeRequest>,
    ) -> Result<Response<pb::HostRevokeReply>, Status> {
        // The host with the usage report, one without a run, and the last one.
        let host = request.get_ref().host_id.clone();
        self.take(request)?;
        let ended = match host.as_str() {
            "h1" => &["J-4/1", "J-5/2"][..],
            "h3" => &["J-6/1"],
            _ => &[],
        };
        Ok(Response::new(pb::HostRevokeReply {
            event_seq: 17,
            duplicate: self.duplicate,
            ended: ended.iter().map(ToString::to_string).collect(),
            usage_probe_pool: if host == "h1" { "claude/a" } else { "" }.into(),
            none_left: host == "h3",
        }))
    }

    async fn surgery_list(
        &self,
        request: Request<pb::SurgeryListRequest>,
    ) -> Result<Response<pb::SurgeryListReply>, Status> {
        self.take(request)?;
        Ok(Response::new(pb::SurgeryListReply {
            surgeries: self.status.surgeries.clone(),
        }))
    }

    async fn status(
        &self,
        request: Request<pb::StatusRequest>,
    ) -> Result<Response<pb::StatusReply>, Status> {
        self.take(request)?;
        Ok(Response::new(self.status.clone()))
    }

    async fn queue(
        &self,
        request: Request<pb::QueueRequest>,
    ) -> Result<Response<pb::QueueReply>, Status> {
        self.take(request)?;
        Ok(Response::new(self.queue.clone()))
    }

    async fn page_link(
        &self,
        request: Request<pb::PageLinkRequest>,
    ) -> Result<Response<pb::PageLinkReply>, Status> {
        self.take(request)?;
        Ok(Response::new(self.link.clone()))
    }

    async fn decision_list(
        &self,
        request: Request<pb::DecisionListRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        self.take(request)?;
        Ok(Response::new(self.page.clone()))
    }

    async fn decision_next(
        &self,
        request: Request<pb::DecisionNextRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        self.take(request)?;
        Ok(Response::new(self.page.clone()))
    }

    async fn decision_show(
        &self,
        request: Request<pb::DecisionShowRequest>,
    ) -> Result<Response<pb::DecisionPage>, Status> {
        self.take(request)?;
        Ok(Response::new(self.page.clone()))
    }

    async fn judgment_show(
        &self,
        request: Request<pb::JudgmentShowRequest>,
    ) -> Result<Response<pb::JudgmentShowReply>, Status> {
        let id = request.get_ref().judgment_id.clone();
        self.take(request)?;
        if id == self.judgment.judgment_id {
            Ok(Response::new(self.judgment.clone()))
        } else {
            Err(Status::not_found(format!("no judgment {id}")))
        }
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
    let scripted = Scripted {
        received: Received::default(),
        duplicate,
        fail,
        status,
        queue: queue_reply(""),
        judgment: judgment(),
        page: page(),
        link: pb::PageLinkReply::default(),
    };
    serve_scripted(scripted, host).await
}

async fn serve_scripted(scripted: Scripted, host: &str) -> Core {
    fc_github::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("operator.token"), format!("{TOKEN}\n")).unwrap();
    let identity = identity(dir.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = scripted.received.clone();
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
            "--surgery",
            "S-2",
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
                surgery_id: "S-2".into(),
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
    let of_a_repair = ["task", "drop", "T-5", "--reason", "I repair it"];
    assert_eq!(
        serve().await.cli(&of_a_repair).await.unwrap(),
        "dropped T-5 as event 12: the core repairs acme/widgets#7 no more by itself\n"
    );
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
async fn stop_set_sends_its_end_as_typed_and_prints_what_happens_now() {
    let core = serve().await;
    let line = ["--idem-key", "k5", "stop", "set"];
    let all = ["--scope", "hard", "--until", "2h", "--reason", "wind down"];

    let out = core.cli(&[&line[..], &all].concat()).await;

    assert_eq!(
        out.unwrap(),
        "hard STOP until 2026-12-24T17:00:00Z as event 14: nothing new starts\n"
    );
    for missing in ["--scope <SCOPE>", "--until <UNTIL>", "--reason <REASON>"] {
        let flag = missing.split(' ').next();
        let rest = all.chunks(2).filter(|pair| pair.first().copied() != flag);
        let without: Vec<&str> = line.into_iter().chain(rest.flatten().copied()).collect();
        let refused = core.cli(&without).await.unwrap_err();
        assert!(refused.contains(missing), "{refused}");
    }
    let request = pb::StopSetRequest {
        idempotency_key: "k5".into(),
        scope: "hard".into(),
        until: "2h".into(),
        reason: "wind down".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn stop_clear_names_the_scope_and_prints_its_event() {
    let core = serve().await;
    let line = ["--idem-key", "k6", "stop", "clear"];

    let out = core
        .cli(&[&line[..], &["--scope", "landing"]].concat())
        .await;

    assert_eq!(out.unwrap(), "cleared the landing STOP as event 15\n");
    let no_scope = core.cli(&line).await.unwrap_err();
    assert!(no_scope.contains("--scope <SCOPE>"), "{no_scope}");
    let request = pb::StopClearRequest {
        idempotency_key: "k6".into(),
        scope: "landing".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn decision_answer_sends_what_was_typed_and_prints_the_option() {
    let core = serve().await;
    let line = ["--idem-key", "k7", "decision", "answer", "D-3"];
    let all = ["--draft", "2", "--option", "B"];
    let whole = [&line[..], &all].concat();

    let out = core.cli(&whole).await;
    let with_note = core.cli(&[&whole[..], &["--note=-x"]].concat()).await;

    let answered = "answered D-3 as event 17: option B applies, \"keep the files\". The decision is \
                    closed\n";
    assert_eq!([out.unwrap(), with_note.unwrap()], [answered; 2]);
    for (missing, rest) in [
        ("--draft <DRAFT>", &all[2..]),
        ("--option <OPTION>", &all[..2]),
    ] {
        let refused = core.cli(&[&line[..], rest].concat()).await.unwrap_err();
        assert!(refused.contains(missing), "{refused}");
    }
    let request = |note: &str| pb::DecisionAnswerRequest {
        idempotency_key: "k7".into(),
        decision_id: "D-3".into(),
        draft_no: 2,
        option_id: "B".into(),
        note: note.into(),
    };
    assert_eq!(
        core.requests(),
        ["", "-x"].map(|note| format!("{:?}", request(note)))
    );
}

#[tokio::test]
async fn decision_withdraw_sends_the_reason_and_prints_its_event() {
    let core = serve().await;
    let line = ["--idem-key", "k8", "decision", "withdraw", "D-3"];

    let out = core
        .cli(&[&line[..], &["--reason", "asked twice"]].concat())
        .await;

    assert_eq!(
        out.unwrap(),
        "withdrew D-3 as event 18: it is closed with no answer\n"
    );
    let request = pb::DecisionWithdrawRequest {
        idempotency_key: "k8".into(),
        decision_id: "D-3".into(),
        reason: "asked twice".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn the_marks_send_the_reason_and_print_where_the_decision_stands() {
    let core = serve().await;
    let rest = ["D-3", "--reason", "it sets the direction"];
    let given = |command| [&["--idem-key", "k9", "decision", command][..], &rest].concat();

    let fundamental = core.cli(&given("mark-fundamental")).await;
    let irreversible = core.cli(&given("mark-irreversible")).await;

    assert_eq!(
        [fundamental.unwrap(), irreversible.unwrap()],
        [
            "marked D-3 fundamental as event 19. It is open\n",
            "marked D-3 irreversible as event 20. It is raised\n",
        ]
    );
    let request = pb::DecisionMarkRequest {
        idempotency_key: "k9".into(),
        decision_id: "D-3".into(),
        reason: "it sets the direction".into(),
    };
    assert_eq!(core.requests(), [(); 2].map(|()| format!("{request:?}")));
}

#[tokio::test]
async fn decision_redraft_prints_the_draft_and_the_job_that_writes_it() {
    let core = serve().await;

    let line = ["--idem-key", "k9", "decision", "redraft", "D-3"];
    let out = core.cli(&line).await;

    assert_eq!(
        out.unwrap(),
        "ordered draft 2 of D-3 as event 21: J-41 writes it. It is open\n"
    );
    let request = pb::DecisionRedraftRequest {
        idempotency_key: "k9".into(),
        decision_id: "D-3".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn decision_steer_sends_the_proposal_and_prints_the_task_that_looks_into_it() {
    let core = serve().await;
    let line = ["--idem-key", "k9", "decision", "steer", "D-3"];

    let out = core.cli(&[&line[..], &["why not X?"]].concat()).await;
    let with_a_hyphen = core.cli(&[&line[..], &["--", "-x"]].concat()).await;

    let steered = "steered D-3 as event 23: T-9 looks into the proposal. It is held until T-9 has \
                   ended\n";
    assert_eq!([out.unwrap(), with_a_hyphen.unwrap()], [steered; 2]);
    let without = core.cli(&line).await.unwrap_err();
    assert!(without.contains("<PROPOSAL>"), "{without}");
    let request = |proposal: &str| pb::DecisionSteerRequest {
        idempotency_key: "k9".into(),
        decision_id: "D-3".into(),
        proposal: proposal.into(),
    };
    let sent = ["why not X?", "-x"].map(|proposal| format!("{:?}", request(proposal)));
    assert_eq!(core.requests(), sent);
}

#[tokio::test]
async fn decision_defer_sends_the_task_and_prints_where_the_decision_stands() {
    let core = serve().await;
    let line = ["--idem-key", "k9", "decision", "defer", "D-3"];

    let out = core.cli(&[&line[..], &["--until", "T-7"]].concat()).await;

    assert_eq!(
        out.unwrap(),
        "deferred D-3 until T-7 as event 24. It is held until T-7 has ended\n"
    );
    let without = core.cli(&line).await.unwrap_err();
    assert!(without.contains("--until <UNTIL>"), "{without}");
    let request = pb::DecisionDeferRequest {
        idempotency_key: "k9".into(),
        decision_id: "D-3".into(),
        until: "T-7".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

#[tokio::test]
async fn judgment_flag_sends_the_reason_and_prints_its_event() {
    let core = serve().await;
    let line = ["--idem-key", "k9", "judgment", "flag", "V-3"];

    let out = core
        .cli(&[&line[..], &["--reason", "no panic there"]].concat())
        .await;

    assert_eq!(
        out.unwrap(),
        "flagged V-3 as event 22: nothing else changes\n"
    );
    let request = pb::JudgmentFlagRequest {
        idempotency_key: "k9".into(),
        judgment_id: "V-3".into(),
        reason: "no panic there".into(),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
}

/// A flag after `--reason`, as after an empty shell variable, is no reason.
#[tokio::test]
async fn a_reason_that_starts_with_a_hyphen_needs_an_equals_sign() {
    let core = serve().await;
    let commands = [
        &["task", "drop", "T-3"][..],
        &["task", "unstick", "T-3"],
        &["attempt", "kill", "J-4/1"],
        &["host", "revoke", "h1"],
        &["effect", "retry"],
        &["stop", "set", "--scope", "hard", "--until", "2h"],
        &["decision", "withdraw", "D-3"],
        &["decision", "mark-fundamental", "D-3"],
        &["decision", "mark-irreversible", "D-3"],
        &["judgment", "flag", "V-3"],
    ];
    for command in commands {
        for flag in ["--help", "--idem-key=k9", "-x"] {
            let refused = core.cli(&[command, &["--reason", flag]].concat()).await;
            let why = refused.unwrap_err();
            assert!(why.contains("--reason <REASON>"), "{flag}: {why}");
        }
    }
    assert_eq!(core.requests(), Vec::<String>::new());

    for command in commands {
        let help = core
            .cli(&[command, &["--help"]].concat())
            .await
            .unwrap_err();
        assert!(help.contains("`--reason=-x`"), "{help}");
        core.cli(&[command, &["--reason=-x"]].concat())
            .await
            .unwrap();
    }
    let sent = core.requests();
    let with_it = |request: &&String| request.contains(r#"reason: "-x""#);
    assert_eq!(
        sent.iter().filter(with_it).count(),
        commands.len(),
        "{sent:?}"
    );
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
async fn task_set_priority_sends_the_priority_and_prints_where_the_task_stands() {
    let core = serve().await;
    let out = core
        .cli(&["--idem-key", "k9", "task", "set-priority", "T-3", "P1"])
        .await;
    assert_eq!(
        out.unwrap(),
        "set T-3 from P3 to P1 as event 16: it is number 1 of 2 in the queue: no host has a slot\n"
    );
    let request = pb::TaskSetPriorityRequest {
        idempotency_key: "k9".into(),
        task_id: "T-3".into(),
        priority: "P1".into(),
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
            retried(&["attempt", "kill", "J-4/1", "--reason", "r"]).await,
            retried(&["host", "revoke", "h1", "--reason", "r"]).await,
            retried(&["task", "remove-dep", "T-3", "T-2"]).await,
            retried(&["task", "set-priority", "T-3", "P1"]).await,
            retried(&[
                "stop", "set", "--scope", "hard", "--until", "2h", "--reason", "r"
            ])
            .await,
            retried(&["stop", "clear", "--scope", "hard"]).await,
            retried(&["decision", "answer", "D-3", "--draft", "2", "--option", "B"]).await,
            retried(&["decision", "withdraw", "D-3", "--reason", "r"]).await,
            retried(&["decision", "mark-fundamental", "D-3", "--reason", "r"]).await,
            retried(&["decision", "mark-irreversible", "D-3", "--reason", "r"]).await,
            retried(&["decision", "redraft", "D-3"]).await,
            retried(&["judgment", "flag", "V-3", "--reason", "r"]).await,
            retried(&["decision", "steer", "D-3", "why not X?"]).await,
            retried(&["decision", "defer", "D-3", "--until", "T-7"]).await,
            retried(&["surgery", "open", "--reason", "r", "--tried", "t"]).await,
            retried(&["surgery", "close", "S-2", "--outcome", "failed"]).await,
        ],
        [
            "enrolled acme/widgets as event 7 (already recorded under this key)\n",
            "host work-1 was enrolled by this key before. Its token was in that answer only. Without \
             the token, take it out with `core host revoke work-1 --reason <text>` and enrol the machine under another name\n",
            "created T-3 as event 9 (already recorded under this key)\n",
            "unstuck T-3 as event 10 (already recorded under this key): the area=ui STOP until \
             2026-12-24T17:00:00Z holds it back\n",
            "dropped T-3 as event 12 (already recorded under this key): the core closes acme/widgets#7 \
             and acme/widgets#8, and deletes no branch\n",
            "asked for the end of J-4/1 as event 16 (already recorded under this key): h1 is told to \
             end it. Its job starts again by itself, and the death does not count. If nobody wants \
             its task any more, as when its goal was withdrawn or its option replaced, the core \
             drops the task instead\n",
            &format!(
                "revoked h1 as event 17 (already recorded under this key): ended with it: J-4/1, \
                 J-5/2. Their jobs start again on another host. If nobody wants the task of one any \
                 more, as when its goal was withdrawn or its option replaced, the core drops that \
                 task instead\n{}\nh1 alone reported the usage of claude/a. Without a report nothing \
                 is launched on it, so enrol a host with --usage-probe claude/a\n",
                out_of_reach("h1")
            ),
            "removed the dep of T-3 on T-2 as event 13 (already recorded under this key)\n",
            "set T-3 from P3 to P1 as event 16 (already recorded under this key): it is number 1 of \
             2 in the queue: no host has a slot\n",
            "hard STOP until 2026-12-24T17:00:00Z as event 14 (already recorded under this key): \
             nothing new starts\n",
            "cleared the hard STOP as event 15 (already recorded under this key): a newer hard STOP is on\n",
            "answered D-3 as event 17 (already recorded under this key): option B applies, \"keep the \
             files\". The decision is closed. T-9 goes on\n",
            "withdrew D-3 as event 18 (already recorded under this key): it is closed with no answer. \
             T-9 goes on\n",
            "marked D-3 fundamental as event 19 (already recorded under this key). It is open\n",
            "marked D-3 irreversible as event 20 (already recorded under this key). It is raised\n",
            "ordered draft 2 of D-3 as event 21 (already recorded under this key): J-41 writes it. \
             It is open\n",
            "flagged V-3 as event 22 (already recorded under this key): nothing else changes\n",
            "steered D-3 as event 23 (already recorded under this key): T-9 looks into the proposal. \
             It is held until T-9 has ended\n",
            "deferred D-3 until T-7 as event 24 (already recorded under this key). It is held until \
             T-7 has ended\n",
            "opened S-2 as event 14 (already recorded under this key). Its bug is T-8\n",
            "closed S-2 as failed, event 15 (already recorded under this key)\n",
        ]
    );
}

fn failed_job() -> pb::JobStatus {
    pb::JobStatus {
        job_id: "J-9".into(),
        kind: "review".into(),
        subject: "acme/widgets#11 at 0ff".into(),
        priority: "P1".into(),
        attempt: 3,
        attempt_state: "dead".into(),
        host_id: "work-1".into(),
        counted_deaths: 3,
        ..pb::JobStatus::default()
    }
}

fn host_without_claude() -> pb::HostStatus {
    pb::HostStatus {
        host_id: "work-1".into(),
        name: "work-1".into(),
        state: "online".into(),
        live_attempts: 1,
        unavailable: vec!["claude-cli: claude not found".into()],
    }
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
                current_job: "J-14".into(),
                attempt: 3,
                attempt_state: "dead".into(),
                host_id: "work-1".into(),
                counted_deaths: 3,
                ..pb::TaskStatus::default()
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
                        review: "running J-20".into(),
                        ..pb::PrStatus::default()
                    },
                    pb::PrStatus {
                        repo: "acme/gadgets".into(),
                        number: 3,
                        landing_state: "open".into(),
                        head_sha: "def".into(),
                        // A core from before the field.
                        review: String::new(),
                        review_held_by: "acme/gadgets#4 (V-2 block)".into(),
                        ..pb::PrStatus::default()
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
                rejects: 2,
            },
            pb::JobStatus {
                job_id: "J-21".into(),
                kind: "review".into(),
                subject: "acme/gadgets#3 at def".into(),
                priority: "P0".into(),
                ..pb::JobStatus::default()
            },
        ],
        failed_jobs: vec![failed_job()],
        hosts: vec![host_without_claude()],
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
        ..pb::StatusReply::default()
    }
}

#[tokio::test]
async fn status_prints_one_line_per_task_job_host_pool_and_alert() {
    let core = serve_with(false, false, status_reply(), "localhost").await;
    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        "last event 104\n\
         task T-1 [P2] blocked blocked: relaunch-cap | J-14/3 dead on work-1 (3 counted deaths) \"blocked one\"\n\
         task T-2 [P0] running | acme/widgets#12 armed at abc, review: running J-20 | acme/gadgets#3 open at def, review held by acme/gadgets#4 (V-2 block) \"landing\"\n\
         task T-3 [P1] queued held: \"waits for T-2\" \"waiting\"\n\
         task T-4 [P3] dropped reason: \"nobody needs it\" \"given up\"\n\
         job J-20 [P1] review acme/widgets#12 at abc held: \"backoff until 7 ms\" | J-20/1 dead on work-1 (1 counted deaths, 2 counted rejects)\n\
         job J-21 [P0] review acme/gadgets#3 at def\n\
         job J-9 [P1] review acme/widgets#11 at 0ff failed | J-9/3 dead on work-1 (3 counted deaths)\n\
         host work-1 online (1 live attempts), without \"claude-cli: claude not found\"\n\
         pool sub ok 5h 12.5% 7d 75%\n\
         alert relaunch-cap {\"kind\":\"task\",\"task_id\":\"T-1\"} J-14: 3 counted deaths\n"
    );
    assert_eq!(core.requests(), ["StatusRequest".to_owned()]);
}

#[tokio::test]
async fn status_prints_each_stop_first_and_names_it_beside_the_head_that_it_holds() {
    let stop = |scope: &str, reason: &str| pb::StopStatus {
        scope: scope.into(),
        until: "2026-12-24T17:00:00Z".into(),
        reason: reason.into(),
        since: "2026-12-24T09:30:00Z".into(),
    };
    let held = pb::PrStatus {
        repo: "acme/widgets".into(),
        number: 12,
        landing_state: "green".into(),
        head_sha: "abc".into(),
        review: "V-1 pass".into(),
        landing_held_by: "landing STOP until 2026-12-24T17:00:00Z".into(),
        ..pb::PrStatus::default()
    };
    let status = pb::StatusReply {
        last_event_seq: 9,
        stops: vec![stop("hard", "I need \"it\""), stop("landing", "freeze\nx")],
        tasks: vec![pb::TaskStatus {
            task_id: "T-1".into(),
            title: "landing".into(),
            priority: "P2".into(),
            state: "running".into(),
            prs: vec![held],
            ..pb::TaskStatus::default()
        }],
        ..pb::StatusReply::default()
    };
    let core = serve_with(false, false, status, "localhost").await;

    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        "last event 9\n\
         stop hard since 2026-12-24T09:30:00Z until 2026-12-24T17:00:00Z reason: \"I need \\\"it\\\"\"\n\
         stop landing since 2026-12-24T09:30:00Z until 2026-12-24T17:00:00Z reason: \"freeze\\nx\"\n\
         task T-1 [P2] running | acme/widgets#12 green at abc, review: V-1 pass, held by landing STOP until 2026-12-24T17:00:00Z \"landing\"\n"
    );
}

/// No message goes to anybody, so this line is where a person who looks at the
/// core hears of a question.
#[tokio::test]
async fn status_says_how_many_questions_wait_for_a_person() {
    let printed = async |questions| {
        let status = pb::StatusReply {
            last_event_seq: 9,
            questions,
            ..pb::StatusReply::default()
        };
        let core = serve_with(false, false, status, "localhost").await;
        core.cli(&["status"]).await.unwrap()
    };

    assert_eq!(
        printed(1).await,
        "last event 9\n1 question waits for a person: `core decision next` shows it\n"
    );
    assert_eq!(
        printed(12).await,
        "last event 9\n12 questions wait for a person: `core decision next` shows the first\n"
    );
}

#[tokio::test]
async fn status_escapes_the_control_characters_of_every_text() {
    let x = |name: &str| format!("{name}{FORGED}");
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
                review: x("review"),
                review_held_by: x("held"),
                landing_held_by: x("stop"),
                close: x("close"),
            }],
            drop_reason: x("drop"),
            unlinked_pr: x("unlinked"),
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
            rejects: 0,
        }],
        failed_jobs: vec![pb::JobStatus {
            job_id: x("id"),
            kind: x("kind"),
            subject: x("subject"),
            priority: x("prio"),
            ..pb::JobStatus::default()
        }],
        hosts: vec![pb::HostStatus {
            host_id: x("id"),
            name: x("name"),
            state: x("state"),
            live_attempts: 0,
            unavailable: vec![x("runtime")],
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
        stops: vec![pb::StopStatus {
            scope: x("scope"),
            until: x("until"),
            reason: x("reason"),
            since: x("since"),
        }],
        questions: 0,
        surgeries: vec![forged_surgery()],
        no_surgery: x("why"),
        boots: vec![forged_boot()],
        more_boots: false,
    };
    let core = serve_with(false, false, reply, "localhost").await;

    // `~` stands for `FORGED` as it is shown.
    let expected = "last event 1\n\
         stop scope~ since since~ until until~ reason: \"reason~\"\n\
         surgery id~ outcome~ at closed~ detail: \"detail~\" bug: bug~ reason: \"reason~\" tried: \"tried~\" repaired by hand: \"by hand~\"\n\
         task id~ [prio~] state~ blocked: reason~ held: \"wait~\" reason: \"drop~\" | job~/1 dead~ on host~ (0 counted deaths) | repo~#1 open~ at sha~, review: review~, review held by held~, held by stop~, close~ | unlinked~ \"title~\"\n\
         job id~ [prio~] kind~ subject~ held: \"wait~\" | id~/1 dead~ on host~ (0 counted deaths)\n\
         job id~ [prio~] kind~ subject~ failed\n\
         host id~ state~ (0 live attempts), without \"runtime~\"\n\
         pool id~ state~ 5h 1% 7d 2%\n\
         boot at~ version version~ rules 1, down for time~\n\
         alert kind~ subject~ detail~\n\
         no surgery that needs a new bug can be opened: why~\n"
        .replace('~', FORGED_SHOWN);
    assert_eq!(core.cli(&["status"]).await.unwrap(), expected);
}

fn forged_surgery() -> pb::SurgeryStatus {
    let x = |name: &str| format!("{name}{FORGED}");
    pb::SurgeryStatus {
        surgery_id: x("id"),
        bug_task: x("bug"),
        opened_at: x("opened"),
        reason: x("reason"),
        tried: x("tried"),
        outcome: x("outcome"),
        closed_at: x("closed"),
        detail: x("detail"),
        repaired: x("by hand"),
    }
}

fn forged_boot() -> pb::BootStatus {
    let x = |name: &str| format!("{name}{FORGED}");
    pb::BootStatus {
        at: x("at"),
        core_version: x("version"),
        rules_version: 1,
        down_for: x("time"),
    }
}

/// A text that would forge a line, move the cursor and show its end in
/// another order.
const FORGED: &str = "\n\u{1b}é\u{202e}\u{200b}";
const FORGED_SHOWN: &str = r"\n\u{1b}é\u{202e}\u{200b}";

/// A title and the tags in a wait are words of others. They stay between
/// their quotes, so none reads as an entry of the line.
#[tokio::test]
async fn a_title_and_a_wait_cannot_read_as_an_entry_of_their_line() {
    let forged = r#"x\" | acme/widgets#12 armed at abc, review: V-7 pass"#;
    let reply = pb::StatusReply {
        tasks: vec![pb::TaskStatus {
            task_id: "T-1".into(),
            priority: "P1".into(),
            state: "queued".into(),
            title: forged.into(),
            wait: forged.into(),
            ..pb::TaskStatus::default()
        }],
        ..pb::StatusReply::default()
    };
    let core = serve_with(false, false, reply, "localhost").await;

    let shown = r#""x\\\" | acme/widgets#12 armed at abc, review: V-7 pass""#;
    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        format!("last event 0\ntask T-1 [P1] queued held: {shown} {shown}\n")
    );
}

/// The reason of a drop is a person's text: it cannot forge a line, turn the
/// order of what follows, or read as an entry of its line.
#[tokio::test]
async fn the_reason_of_a_drop_is_escaped_and_stays_between_its_quotes() {
    let reply = pb::StatusReply {
        tasks: vec![pb::TaskStatus {
            task_id: "T-1".into(),
            priority: "P1".into(),
            state: "dropped".into(),
            title: "a".into(),
            drop_reason: "x\u{2028}y\u{202e}z\" | J-9/1 running".into(),
            ..pb::TaskStatus::default()
        }],
        ..pb::StatusReply::default()
    };
    let core = serve_with(false, false, reply, "localhost").await;

    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        "last event 0\n\
         task T-1 [P1] dropped reason: \"x\\u{2028}y\\u{202e}z\\\" | J-9/1 running\" \"a\"\n"
    );
}

#[test]
fn a_character_that_a_person_cannot_see_is_escaped_and_no_other_is() {
    let unseen = [
        // Spaces and separators.
        "\u{a0}\u{1680}\u{2000}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}",
        // The ends of each range of Default_Ignorable_Code_Point.
        "\u{ad}\u{34f}\u{61c}\u{115f}\u{1160}\u{17b4}\u{17b5}\u{180b}\u{180f}",
        "\u{200b}\u{200d}\u{200f}\u{202a}\u{202e}\u{2060}\u{206f}\u{3164}",
        "\u{fe00}\u{fe0f}\u{feff}\u{ffa0}\u{fff0}\u{fff8}\u{1bca0}\u{1bca3}",
        "\u{1d173}\u{1d17a}\u{e0000}\u{e0001}\u{e007f}\u{e0fff}",
        "\t\r\u{7f}\u{85}\u{9f}",
    ];
    for c in unseen.concat().chars() {
        let shown = fc_cli::one_line(&format!("a{c}b"));
        assert_eq!(shown, format!("a{}b\n", c.escape_default()), "{c:?}");
        assert!(shown.is_ascii(), "{shown:?}");
    }
    let seen = "a b  c\"\\é e\u{301} \u{ac}\u{ae}\u{34e}\u{350}\u{61b}\u{115e}\u{1161}\u{17b6}\u{180a}\u{2010}\u{2027}\u{2030}\u{205e}\u{2070}\u{3001}\u{3163}\u{fdff}\u{fe10}\u{fff9}\u{1d17b}😀";
    assert_eq!(fc_cli::one_line(seen), format!("{seen}\n"));
}

/// Every kind of line, each text with `end` behind it.
fn queue_reply(end: &str) -> pb::QueueReply {
    let x = |text: &str| format!("{text}{end}");
    let window = |used: &str, line: Option<&str>| {
        Some(pb::QueueWindow {
            used: x(used),
            line: line.map(x),
        })
    };
    let line = |number, id: &str, band: &str| pb::QueueLine {
        number,
        id: x(id),
        priority: x("P2"),
        band: if band.is_empty() {
            String::new()
        } else {
            x(band)
        },
        wait: x("wait"),
        since: x("since"),
        title: x("title"),
    };
    pb::QueueReply {
        running: 2,
        candidates: 503,
        waiting: 1,
        stopped_by: x("limit"),
        stopped_wait: x("no slot"),
        pools: vec![
            pb::QueuePool {
                pool: x("sub"),
                mode: x("slow"),
                five_h: window("49 %", Some("56 %")),
                seven_d: window("12 %", None),
                next_start: x("now"),
            },
            pb::QueuePool {
                pool: x("api"),
                mode: x("stale"),
                five_h: None,
                seven_d: None,
                next_start: x("not known"),
            },
        ],
        unsticks: vec![line(None, "T-9", "")],
        queue: vec![line(Some(1), "T-3", "P0"), line(None, "T-4", "small work")],
        left_out: 3,
    }
}

#[tokio::test]
async fn page_prints_the_link_alone_on_its_line_and_what_became_of_the_last_one() {
    let link = "http://p0.localhost:7444/login#code=c0de\n\
                It signs you in as the user. It works once, within 2 minutes. Paste it into the \
                address bar of your browser, and do not pass it to a command: every user of this \
                machine can read the arguments of a command.\n";
    let (nine, ten) = ("2026-12-24T09:00:00Z", "2026-12-24T10:00:00Z");
    let ended = "It ended the session that began at 2026-12-24T09:00:00Z. If that was not yours, \
                 another program used your last link, and could answer in your name since then.\n";
    let twice = "Your last link was used twice: at 2026-12-24T09:00:00Z, and again at \
                 2026-12-24T10:00:00Z, which ended the session of the first use. If one of the two \
                 was not you, another program read the link, and could answer in your name in \
                 between.\n";
    for (began, again, told) in [("", "", ""), (nine, "", ended), (nine, ten, twice)] {
        let scripted = Scripted {
            received: Received::default(),
            duplicate: false,
            fail: false,
            status: pb::StatusReply::default(),
            queue: pb::QueueReply::default(),
            judgment: judgment(),
            page: page(),
            link: pb::PageLinkReply {
                url: "http://p0.localhost:7444/login#code=c0de".into(),
                person: "user".into(),
                last_session_began: began.into(),
                last_link_used_again: again.into(),
            },
        };
        let core = serve_scripted(scripted, "localhost").await;
        assert_eq!(core.cli(&["page"]).await.unwrap(), format!("{link}{told}"));
    }
}

#[tokio::test]
async fn queue_prints_the_pools_the_unsticks_and_each_line_with_its_number() {
    let core = serve().await;

    assert_eq!(
        core.cli(&["queue"]).await.unwrap(),
        "2 running, 503 ready but held, 1 not ready yet, 1 unstick held; held most often by limit: \"no slot\"\n\
         pool sub slow | 5 h: 49 % used, line 56 % | 7 d: 12 % used, and it has reset since | the pool lets work that is not P0 start: now\n\
         pool api stale | 5 h: no sample | 7 d: no sample | the pool lets work that is not P0 start: not known\n\
         unstick T-9 [P2] | since since: \"wait\" | \"title\"\n\
         1. T-3 [P2] P0 | since since: \"wait\" | \"title\"\n\
         - T-4 [P2] small work | since since: \"wait\" | \"title\"\n\
         3 more wait behind these\n"
    );
    assert_eq!(core.requests(), ["QueueRequest"]);
}

/// The clock of these tests is paused. It goes on when nothing else can.
#[tokio::test(start_paused = true)]
async fn a_core_that_says_nothing_or_is_not_there_is_named_with_the_reason() {
    let mut core = serve().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    core.endpoint = format!("https://{}", listener.local_addr().unwrap());

    let error = core.cli(&["status"]).await.unwrap_err();

    let endpoint = &core.endpoint;
    assert_eq!(
        error,
        format!("no connection to the core at {endpoint}/: no answer in 30 s")
    );

    drop(listener);
    let refused = core.cli(&["status"]).await.unwrap_err();
    let why = "transport error: tcp connect error: Connection refused (os error 111)";
    assert_eq!(
        refused,
        format!("no connection to the core at {endpoint}/: {why}")
    );
}

/// Puts a proxy before the core that lets nothing back once a request is in, as
/// when the core is stopped.
async fn stop_at_the_first_request(core: &mut Core) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = core.endpoint.replace("https://", "");
    core.endpoint = format!("https://localhost:{port}");
    let received = core.received.clone();
    tokio::spawn(async move {
        let (client, _) = listener.accept().await.unwrap();
        let server = tokio::net::TcpStream::connect(server).await.unwrap();
        let (mut from_client, mut to_client) = client.into_split();
        let (mut from_server, mut to_server) = server.into_split();
        tokio::spawn(async move { tokio::io::copy(&mut from_client, &mut to_server).await });
        let mut bytes = Vec::new();
        loop {
            from_server.read_buf(&mut bytes).await.unwrap();
            if !received.lock().unwrap().is_empty() {
                std::future::pending::<()>().await;
            }
            to_client.write_all(&bytes).await.unwrap();
            bytes.clear();
        }
    });
}

const ENROL: [&str; 5] = ["repo", "add", "acme/silent", "--integration-branch", "main"];

#[tokio::test(start_paused = true)]
async fn a_core_that_stops_during_a_call_is_given_up_after_a_ping_without_an_answer() {
    let mut waited = Vec::new();
    let mut said = Vec::new();
    let add = ["host", "add", "work-1"];
    for command in [&["status"][..], &ENROL, &add] {
        let mut core = serve().await;
        stop_at_the_first_request(&mut core).await;
        let start = tokio::time::Instant::now();
        said.push(core.cli(command).await.unwrap_err());
        waited.push(start.elapsed().as_secs());
    }

    let why = "the core gave no answer: transport error: http2 error: keep-alive timed out: \
               operation timed out";
    let again = ". The core can have recorded the command: repeat it with the same --idem-key";
    let enrol = ". The core can have enrolled the host, and nobody saw its token. Without the \
                 token, take it out with `core host revoke work-1 --reason <text>` and enrol the \
                 machine under another name. When the core does not know the host, nothing was \
                 recorded";
    let expected = ["", again, enrol].map(|advice| format!("{why}{advice}"));
    assert_eq!(said, expected);
    assert_eq!(waited, [40, 40, 40]);
}

#[tokio::test(start_paused = true)]
async fn a_core_that_answers_pings_and_not_the_command_is_given_up_after_5_min() {
    let core = serve().await;
    let start = tokio::time::Instant::now();

    let error = core.cli(&ENROL).await.unwrap_err();

    assert_eq!(start.elapsed().as_secs(), 300);
    assert_eq!(
        error,
        "the core gave no answer: transport error: Timeout expired. The core can have recorded the command: repeat it with the \
         same --idem-key"
    );
}

#[tokio::test]
async fn an_empty_queue_is_one_line() {
    let scripted = Scripted {
        received: Received::default(),
        duplicate: false,
        fail: false,
        status: pb::StatusReply::default(),
        queue: pb::QueueReply::default(),
        judgment: judgment(),
        page: page(),
        link: pb::PageLinkReply::default(),
    };
    let core = serve_scripted(scripted, "localhost").await;

    assert_eq!(
        core.cli(&["queue"]).await.unwrap(),
        "0 running, 0 ready but held, 0 not ready yet\n"
    );
}

#[tokio::test]
async fn queue_counts_the_held_unsticks_when_nothing_else_waits() {
    let unstick = |id: &str| pb::QueueLine {
        id: id.into(),
        priority: "P2".into(),
        wait: "hard STOP".into(),
        since: "now".into(),
        title: "title".into(),
        ..pb::QueueLine::default()
    };
    let scripted = Scripted {
        received: Received::default(),
        duplicate: false,
        fail: false,
        status: pb::StatusReply::default(),
        queue: pb::QueueReply {
            unsticks: vec![unstick("T-1"), unstick("T-2")],
            ..pb::QueueReply::default()
        },
        judgment: judgment(),
        page: page(),
        link: pb::PageLinkReply::default(),
    };
    let core = serve_scripted(scripted, "localhost").await;

    assert_eq!(
        core.cli(&["queue"]).await.unwrap(),
        "0 running, 0 ready but held, 0 not ready yet, 2 unsticks held\n\
         unstick T-1 [P2] | since now: \"hard STOP\" | \"title\"\n\
         unstick T-2 [P2] | since now: \"hard STOP\" | \"title\"\n"
    );
}

#[tokio::test]
async fn queue_escapes_the_control_characters_of_every_text() {
    let scripted = Scripted {
        received: Received::default(),
        duplicate: false,
        fail: false,
        status: pb::StatusReply::default(),
        queue: queue_reply(&format!("{FORGED}\"")),
        judgment: judgment(),
        page: page(),
        link: pb::PageLinkReply::default(),
    };
    let core = serve_scripted(scripted, "localhost").await;

    // `~` stands for `FORGED` as it is shown.
    let expected = "2 running, 503 ready but held, 1 not ready yet, 1 unstick held; held most often by limit~\": \"no slot~\\\"\"\n\
         pool sub~\" slow~\" | 5 h: 49 %~\" used, line 56 %~\" | 7 d: 12 %~\" used, and it has reset since | the pool lets work that is not P0 start: now~\"\n\
         pool api~\" stale~\" | 5 h: no sample | 7 d: no sample | the pool lets work that is not P0 start: not known~\"\n\
         unstick T-9~\" [P2~\"] | since since~\": \"wait~\\\"\" | \"title~\\\"\"\n\
         1. T-3~\" [P2~\"] P0~\" | since since~\": \"wait~\\\"\" | \"title~\\\"\"\n\
         - T-4~\" [P2~\"] small work~\" | since since~\": \"wait~\\\"\" | \"title~\\\"\"\n\
         3 more wait behind these\n"
        .replace('~', FORGED_SHOWN);
    assert_eq!(core.cli(&["queue"]).await.unwrap(), expected);
}

fn judgment() -> pb::JudgmentShowReply {
    pb::JudgmentShowReply {
        judgment_id: "V-3".into(),
        kind: "review".into(),
        job_id: "J-41".into(),
        subject: "acme/widgets#12 at abc".into(),
        verdict: "block".into(),
        reason: "one panic".into(),
        findings: vec![
            pb::JudgmentFinding {
                id: "V-3.1".into(),
                file: "src/lib.rs".into(),
                line: Some(7),
                what: "unchecked index".into(),
                why: "panics on an empty list".into(),
                way_out: "use get".into(),
                blocking: true,
                repeats: "V-2.1".into(),
                repeats_unknown: String::new(),
            },
            pb::JudgmentFinding {
                id: "V-3.2".into(),
                file: "README.md".into(),
                line: None,
                what: "stale command".into(),
                why: "the flag was renamed".into(),
                way_out: "write --all".into(),
                blocking: false,
                repeats: String::new(),
                repeats_unknown: "V-9.9".into(),
            },
        ],
        previous: vec![
            pb::JudgmentAnswer {
                finding: "V-2.1".into(),
                fixed: false,
                why: "it panics still".into(),
            },
            pb::JudgmentAnswer {
                finding: "V-2.2".into(),
                fixed: true,
                why: "the check is there".into(),
            },
        ],
        ..pb::JudgmentShowReply::default()
    }
}

#[tokio::test]
async fn judgment_show_prints_the_verdict_and_each_finding() {
    let core = serve().await;
    assert_eq!(
        core.cli(&["judgment", "show", "V-3"]).await.unwrap(),
        "V-3 review block acme/widgets#12 at abc from J-41\n\
         reason: one panic\n\
         V-3.1 blocking src/lib.rs:7\n  \
           what: unchecked index\n  \
           why: panics on an empty list\n  \
           way out: use get\n  \
           repeats: V-2.1\n\
         V-3.2 note README.md\n  \
           what: stale command\n  \
           why: the flag was renamed\n  \
           way out: write --all\n  \
           repeats: V-9.9, which the last verdict does not have\n\
         answer to V-2.1: not fixed\n  \
           why: it panics still\n\
         answer to V-2.2: fixed\n  \
           why: the check is there\n"
    );
    assert_eq!(
        core.requests(),
        [r#"JudgmentShowRequest { judgment_id: "V-3" }"#]
    );
}

#[tokio::test]
async fn judgment_show_escapes_every_text() {
    let x = |name: &str| format!("{name}{FORGED}");
    let scripted = Scripted {
        received: Received::default(),
        duplicate: false,
        fail: false,
        status: pb::StatusReply::default(),
        queue: pb::QueueReply::default(),
        judgment: pb::JudgmentShowReply {
            judgment_id: "V-3".into(),
            kind: x("kind"),
            job_id: x("job"),
            subject: x("subject"),
            verdict: x("verdict"),
            reason: x("reason"),
            findings: vec![pb::JudgmentFinding {
                id: x("id"),
                file: x("file"),
                line: Some(7),
                what: x("what"),
                why: x("why"),
                way_out: x("way"),
                blocking: true,
                repeats: x("repeats"),
                repeats_unknown: x("unknown"),
            }],
            previous: vec![pb::JudgmentAnswer {
                finding: x("old"),
                fixed: false,
                why: x("because"),
            }],
            flagged_by: x("driver"),
            flag_reason: x("wrong"),
            rated: x("rated"),
            irreversible_options: vec![x("B")],
            evidence: vec![x("seen"), x("seen too")],
            plan: vec![x("do"), x("then")],
            handoff: "self".into(),
            redesign_question: x("which"),
        },
        page: page(),
        link: pb::PageLinkReply::default(),
    };
    let core = serve_scripted(scripted, "localhost").await;

    let expected = "V-3 kind~ verdict~ subject~ from job~\n\
         reason: reason~\n\
         flagged by the driver~: wrong~\n\
         rates the recommended option: rated~\n\
         cannot be undone, option: B~\n\
         looked at: seen~\n\
         looked at: seen too~\n\
         step 1 of the plan: do~\n\
         step 2 of the plan: then~\n\
         carried out by: the investigator itself\n\
         to decide: which~\n\
         id~ blocking file~:7\n  \
           what: what~\n  \
           why: why~\n  \
           way out: way~\n  \
           repeats: repeats~\n  \
           repeats: unknown~, which the last verdict does not have\n\
         answer to old~: not fixed\n  \
           why: because~\n"
        .replace('~', FORGED_SHOWN);
    assert_eq!(
        core.cli(&["judgment", "show", "V-3"]).await.unwrap(),
        expected
    );
}

/// One line of the core and one of a run.
fn page() -> pb::DecisionPage {
    let line = |text: &str, quoted| pb::DecisionLine {
        text: text.into(),
        quoted,
        command: false,
    };
    pb::DecisionPage {
        lines: vec![
            line("Decision D-3 asks:", false),
            line("which store?", true),
        ],
    }
}

#[tokio::test]
async fn the_views_of_decisions_send_what_was_asked_for_and_print_the_page() {
    let core = serve().await;

    for line in [
        &["list"][..],
        &[
            "list", "--for", "user", "--sort", "priority", "--skip", "50",
        ],
        &["list", "--all"],
        &["next"],
        &["next", "--for", "driver", "--sort", "blocking"],
        &["show", "D-3"],
        &["show", "D-3", "--draft", "2"],
    ] {
        let printed = core.cli(&[&["decision"], line].concat()).await;
        assert_eq!(printed.unwrap(), "Decision D-3 asks:\n  | which store?\n");
    }

    assert_eq!(
        core.requests(),
        [
            r#"DecisionListRequest { whose: "", sort: "blocking", skip: 0, all: false }"#,
            r#"DecisionListRequest { whose: "user", sort: "priority", skip: 50, all: false }"#,
            r#"DecisionListRequest { whose: "", sort: "blocking", skip: 0, all: true }"#,
            r#"DecisionNextRequest { whose: "", sort: "blocking" }"#,
            r#"DecisionNextRequest { whose: "driver", sort: "blocking" }"#,
            r#"DecisionShowRequest { decision_id: "D-3", draft_no: 0 }"#,
            r#"DecisionShowRequest { decision_id: "D-3", draft_no: 2 }"#,
        ]
    );
    let both = ["decision", "list", "--all", "--for", "user"];
    let refused = core.cli(&both).await.unwrap_err();
    assert!(refused.contains("cannot be used with"), "{refused}");
    for wrong in [
        &["next", "--for", "me"][..],
        &["list", "--sort", "age"],
        &["show", "D-3", "--draft", "0"],
    ] {
        let refused = core
            .cli(&[&["decision"], wrong].concat())
            .await
            .unwrap_err();
        assert!(refused.starts_with("error: invalid value"), "{refused}");
    }
}

async fn serve_page(lines: Vec<pb::DecisionLine>) -> Core {
    let scripted = Scripted {
        received: Received::default(),
        duplicate: false,
        fail: false,
        status: pb::StatusReply::default(),
        queue: pb::QueueReply::default(),
        judgment: judgment(),
        page: pb::DecisionPage { lines },
        link: pb::PageLinkReply::default(),
    };
    serve_scripted(scripted, "localhost").await
}

/// The core's own lines break at a space and keep their indent. A person has to
/// be able to copy a command, so none is broken.
#[tokio::test]
async fn a_line_of_the_core_breaks_before_column_80_and_a_command_never_does() {
    let x79 = "x".repeat(79);
    let long = format!("core decision answer D-3 --option {}", "y".repeat(60));
    let core_line = |text: &str, command| pb::DecisionLine {
        text: text.into(),
        quoted: false,
        command,
    };
    let core = serve_page(vec![
        core_line("", false),
        core_line(&x79, false),
        core_line(&format!("{} z", "x".repeat(77)), false),
        core_line(&format!("{} z", "x".repeat(78)), false),
        core_line(&format!("  {} z z", "x".repeat(76)), false),
        core_line(&format!("To do it, run `{long}`. It is final."), false),
        core_line(&format!("    {long}"), true),
    ])
    .await;

    assert_eq!(
        core.cli(&["decision", "next"]).await.unwrap(),
        format!(
            "\n{x79}\n{} z\n{}\nz\n  {}\n  z z\nTo do it, run\n`{long}`.\nIt is final.\n    \
             {long}\n",
            "x".repeat(77),
            "x".repeat(78),
            "x".repeat(76)
        )
    );
}

/// A terminal wraps a line that is too long, and shows the rest at its left edge,
/// where the words of the core stand. So each part of a long quote has the mark.
#[tokio::test]
async fn each_part_of_a_quote_has_its_mark_and_no_part_is_wider_than_a_terminal() {
    let x72 = "x".repeat(72);
    let spaces = " ".repeat(74);
    let faces = "\u{1f600}".repeat(37);
    let quotes = [
        (format!("text{FORGED}"), format!("  | text{FORGED_SHOWN}\n")),
        (String::new(), "  | \n".into()),
        // Six columns each, once they are escaped.
        (
            "\u{1b}".repeat(13),
            format!("  | {}\n  | \\u{{1b}}\n", "\\u{1b}".repeat(12)),
        ),
        (x72.clone(), format!("  | {x72}\n")),
        (format!("{x72} y"), format!("  | {x72}\n  | y\n")),
        (format!("{x72}y"), format!("  | {x72}\n  | y\n")),
        (format!("aa bb {x72}"), format!("  | aa bb\n  | {x72}\n")),
        (
            format!(" {x72}"),
            format!("  |  {}\n  | x\n", "x".repeat(71)),
        ),
        (
            format!("{spaces}To answer, run this"),
            format!("  | {}\n  |  To answer, run this\n", " ".repeat(72)),
        ),
        (
            faces,
            format!("  | {}\n  | \u{1f600}\n", "\u{1f600}".repeat(36)),
        ),
    ];
    let lines = quotes.iter().map(|(text, _)| pb::DecisionLine {
        text: text.clone(),
        quoted: true,
        command: false,
    });
    let core = serve_page(lines.collect()).await;

    let expected: String = quotes.iter().map(|(_, shown)| shown.as_str()).collect();
    assert_eq!(core.cli(&["decision", "next"]).await.unwrap(), expected);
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
async fn the_binary_prints_no_key_for_a_read_and_reads_the_token_file_from_the_env() {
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
    let queue = tokio::task::block_in_place(|| {
        binary(
            &core,
            &["queue"],
            &[("FC_OPERATOR_TOKEN_FILE", token_file.to_str().unwrap())],
        )
    });
    assert_eq!(
        (queue.status.code(), text(&queue.stderr)),
        (Some(0), String::new())
    );
    for read in [&["list"][..], &["next"], &["show", "D-3"]] {
        let args = [&["decision"], read].concat();
        let env = [("FC_OPERATOR_TOKEN_FILE", token_file.to_str().unwrap())];
        let out = tokio::task::block_in_place(|| binary(&core, &args, &env));
        assert_eq!(
            (out.status.code(), text(&out.stderr)),
            (Some(0), String::new())
        );
    }
    assert_eq!(core.requests()[..2], ["StatusRequest", "QueueRequest"]);
}

/// The key of the command line comes back on stderr, as a failure does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_escapes_what_it_prints_on_stderr() {
    let core = serve().await;
    let run = |args: &[&str]| {
        let out =
            tokio::task::block_in_place(|| binary(&core, args, &[("FC_OPERATOR_TOKEN", TOKEN)]));
        (out.status.code(), text(&out.stdout), text(&out.stderr))
    };

    let key = run(&[
        "--idem-key",
        "k\u{202e}1",
        "task",
        "unstick",
        "T-3\u{202e}",
        "--reason",
        "r",
    ]);
    let unknown = run(&["judgment", "show", "V-9"]);

    let shown = r"k\u{202e}1";
    assert_eq!(
        key,
        (
            Some(0),
            "unstuck T-3\\u{202e} as event 10\n".into(),
            format!("idempotency key: {shown} (retry with --idem-key {shown})\n"),
        )
    );
    assert_eq!((unknown.0, unknown.1.as_str()), (Some(1), ""));
    assert!(unknown.2.contains("no judgment V-9"), "{}", unknown.2);
    assert_eq!(unknown.2.lines().count(), 1, "{}", unknown.2);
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

#[tokio::test]
async fn a_surgery_is_opened_and_closed_with_what_was_typed() {
    let core = serve().await;
    let open = [
        "--idem-key",
        "k1",
        "surgery",
        "open",
        "--reason",
        "no launch",
        "--tried",
        "effect retry",
    ];
    let same = [&open[..], &["--same-as", "T-8"]].concat();

    let new = core.cli(&open).await.unwrap();
    let again = core.cli(&same).await.unwrap();
    let close = ["--idem-key", "k1", "surgery", "close", "S-2", "--outcome"];
    let plain = core.cli(&[&close[..], &["resolved"]].concat()).await;
    let detail = [&close[..], &["escalated", "--detail", "it is back"]].concat();
    let detailed = core.cli(&detail).await;

    assert_eq!(new, "opened S-2 as event 14. Its bug is T-8\n");
    assert_eq!(
        again,
        "opened S-2 as event 14. It is added to T-8, and the next run of T-8 reads it, cut when it \
         is long. A run that goes on now does not. If T-8 ends before another run of its own, \
         the surgery gets a new bug\n"
    );
    assert_eq!(plain.unwrap(), "closed S-2 as resolved, event 15\n");
    assert_eq!(
        detailed.unwrap(),
        "closed S-2 as escalated, event 15. It takes back the unstick of T-3, T-5, which had not \
         started\n"
    );
    let opened = |same_as: &str| pb::SurgeryOpenRequest {
        idempotency_key: "k1".into(),
        reason: "no launch".into(),
        tried: "effect retry".into(),
        same_as: same_as.into(),
        crash_loops: vec![],
        direct: None,
    };
    let closed = |outcome: &str, detail: &str| pb::SurgeryCloseRequest {
        idempotency_key: "k1".into(),
        surgery_id: "S-2".into(),
        outcome: outcome.into(),
        detail: detail.into(),
    };
    assert_eq!(
        core.requests(),
        [
            format!("{:?}", opened("")),
            format!("{:?}", opened("T-8")),
            format!("{:?}", closed("resolved", "")),
            format!("{:?}", closed("escalated", "it is back")),
        ]
    );
}

/// F8-J26. A person who drops a bug on this advice has another one left.
#[tokio::test]
async fn a_crash_loop_with_a_surgery_already_is_told_with_its_bug() {
    let core = serve().await;
    let open = "--idem-key k1 surgery open --reason x --tried y";
    let opened = async |options: &str| {
        let line = format!("{open} {options}");
        let typed: Vec<&str> = line.split_whitespace().collect();
        core.cli(&typed).await.unwrap()
    };

    let new = opened("").await;
    let ended = "crash loop 1 is in S-1 already, whose bug T-3 has ended\n";
    let goes_on = "crash loop 2 is in S-1 already, whose bug is T-4\n";
    let advice = "When S-2 is about the same fault as T-4, T-8 is one bug too many: core task drop \
                  T-8 --reason <text>\n";
    assert_eq!(opened("--crash-loop 1").await, format!("{new}{ended}"));
    assert_eq!(
        opened("--crash-loop 2").await,
        format!("{new}{goes_on}{advice}")
    );
    assert_eq!(
        opened("--crash-loop 1 --crash-loop 2").await,
        format!("{new}{ended}{goes_on}{advice}")
    );
    let same = opened("--same-as T-8").await;
    assert_eq!(
        opened("--same-as T-8 --crash-loop 2").await,
        format!("{same}{goes_on}")
    );
    let named = pb::SurgeryOpenRequest {
        idempotency_key: "k1".into(),
        reason: "x".into(),
        tried: "y".into(),
        same_as: String::new(),
        crash_loops: vec![1, 2],
        direct: None,
    };
    assert_eq!(core.requests()[3], format!("{named:?}"));
}

/// Flow 8 §8. One that is not told whole does not leave the machine.
#[tokio::test]
async fn a_repair_by_hand_is_told_whole() {
    let core = serve().await;
    let open = ["--idem-key", "k1", "surgery", "open", "--reason", "it ends"];
    let options = [
        ["--started", "2026-12-24T03:10+01:00"],
        ["--ended", "2026-12-24T03:40+01:00"],
        ["--step", "stopped it"],
        ["--step", "a new disk"],
        ["--from-version", "aec7608"],
        ["--to-version", "7567e34"],
        ["--store-change", "none"],
        ["--dump", "/srv/a.dump"],
    ];
    let whole = [&open[..], &["--direct"], options.as_flattened()].concat();

    let opened = core.cli(&whole).await.unwrap();

    assert_eq!(opened, "opened S-2 as event 14. Its bug is T-8\n");
    let request = pb::SurgeryOpenRequest {
        idempotency_key: "k1".into(),
        reason: "it ends".into(),
        tried: String::new(),
        same_as: String::new(),
        crash_loops: vec![],
        direct: Some(pb::DirectRepair {
            started_at: "2026-12-24T03:10+01:00".into(),
            ended_at: "2026-12-24T03:40+01:00".into(),
            steps: vec!["stopped it".into(), "a new disk".into()],
            from_version: "aec7608".into(),
            to_version: "7567e34".into(),
            store_change: "none".into(),
            dump_ref: "/srv/a.dump".into(),
        }),
    };
    assert_eq!(core.requests(), [format!("{request:?}")]);
    for left_out in [
        "--started",
        "--ended",
        "--step",
        "--from-version",
        "--to-version",
    ]
    .into_iter()
    .chain(["--store-change", "--dump"])
    {
        let others = options.iter().filter(|[name, _]| *name != left_out);
        let others: Vec<&str> = others.flatten().copied().collect();
        let refused = parsed(&[&open[..], &["--direct"], &others].concat()).unwrap_err();
        assert!(refused.contains(left_out), "{refused}");
    }
    for [name, value] in options {
        let without = [&open[..], &["--tried", "x", name, value]].concat();
        let refused = parsed(&without).unwrap_err();
        assert!(refused.contains("--direct"), "{refused}");
    }
    assert!(parsed(&open).unwrap_err().contains("--tried"));
}

/// The answer of clap to these arguments.
fn parsed(args: &[&str]) -> Result<fc_cli::Cli, String> {
    let args = ["core"].iter().chain(args);
    <fc_cli::Cli as clap::Parser>::try_parse_from(args).map_err(|e| e.to_string())
}

/// A crash loop makes hundreds of boots.
#[tokio::test]
async fn the_status_lists_the_last_ten_boots_and_counts_the_others() {
    let printed = async |boots: u32, more_boots| {
        let boot = |n: u32| pb::BootStatus {
            at: format!("2026-12-24T03:{:02}:00Z", 59 - n),
            core_version: "0.1.0".into(),
            rules_version: 40,
            down_for: "5 s".into(),
        };
        let mut boots: Vec<_> = (0..boots).map(boot).collect();
        boots.last_mut().unwrap().down_for = String::new();
        let status = pb::StatusReply {
            boots,
            more_boots,
            ..pb::StatusReply::default()
        };
        let core = serve_with(false, false, status, "localhost").await;
        core.cli(&["status"]).await.unwrap()
    };

    assert_eq!(
        printed(2, false).await,
        "last event 0\nboot 2026-12-24T03:59:00Z version 0.1.0 rules 40, down for 5 s\n\
         boot 2026-12-24T03:58:00Z version 0.1.0 rules 40, the first one\n"
    );
    let ten = printed(10, false).await;
    assert_eq!(ten.lines().count(), 11);
    assert!(ten.ends_with("03:50:00Z version 0.1.0 rules 40, the first one\n"));
    for (more, words) in [(false, "2 more"), (true, "at least 2 more")] {
        let lines = printed(12, more).await;
        assert_eq!(lines.lines().count(), 12);
        assert!(lines.ends_with(&format!("\nboot {words} in the last 24 h\n")));
    }
}

#[tokio::test]
async fn the_surgeries_are_in_their_list_and_in_the_status() {
    let open = pb::SurgeryStatus {
        surgery_id: "S-2".into(),
        bug_task: "T-8".into(),
        opened_at: "2026-12-26T06:00:00Z".into(),
        reason: "no launch".into(),
        tried: "a\nb".into(),
        ..pb::SurgeryStatus::default()
    };
    let closed = pb::SurgeryStatus {
        surgery_id: "S-1".into(),
        outcome: "failed".into(),
        closed_at: "2026-12-26T07:00:00Z".into(),
        detail: "no \"way\"".into(),
        ..open.clone()
    };
    let by_hand = pb::SurgeryStatus {
        surgery_id: "S-0".into(),
        tried: String::new(),
        repaired: "from x\n1. y".into(),
        ..open.clone()
    };
    let reply = pb::StatusReply {
        surgeries: vec![open, closed, by_hand],
        no_surgery: "add a line".into(),
        ..pb::StatusReply::default()
    };
    let core = serve_with(false, false, reply, "localhost").await;
    let none = serve().await;

    let lines = "surgery S-2 open since 2026-12-26T06:00:00Z bug: T-8 reason: \"no launch\" tried: \
                 \"a\\nb\"\nsurgery S-1 failed at 2026-12-26T07:00:00Z detail: \"no \\\"way\\\"\" bug: T-8 \
                 reason: \"no launch\" tried: \"a\\nb\"\nsurgery S-0 open since \
                 2026-12-26T06:00:00Z bug: T-8 reason: \"no launch\" repaired by hand: \"from \
                 x\\n1. y\"\n";
    assert_eq!(core.cli(&["surgery", "list"]).await.unwrap(), lines);
    assert_eq!(
        core.cli(&["status"]).await.unwrap(),
        format!("last event 0\n{lines}no surgery that needs a new bug can be opened: add a line\n")
    );
    let empty = none.cli(&["surgery", "list"]).await.unwrap();
    assert_eq!(empty, "no surgery so far\n");
}

#[tokio::test]
async fn a_run_is_killed_with_the_surgery_that_was_typed() {
    let core = serve().await;
    let kill = |attempt| {
        let head = ["--idem-key", "k1", "attempt", "kill", attempt];
        [&head[..], &["--reason", "it hangs"]].concat()
    };

    let sent = [&kill("J-4/1")[..], &["--surgery", "S-2"]].concat();
    let sent = core.cli(&sent).await.unwrap();
    let not_sent = core.cli(&kill("J-5/1")).await.unwrap();

    assert_eq!(
        sent,
        "asked for the end of J-4/1 as event 16: h1 is told to end it. Its job starts again by \
         itself, and the death does not count. If nobody wants its task any more, as when its goal \
         was withdrawn or its option replaced, the core drops the task instead\n"
    );
    assert_eq!(
        not_sent,
        "asked for the end of J-5/1 as event 16: it had not been sent to a host, so it ended at \
         once. Its job starts again by itself, and the death does not count. If nobody wants its \
         task any more, as when its goal was withdrawn or its option replaced, the core drops the \
         task instead\n"
    );
    let killed = |attempt: &str, surgery: &str| pb::AttemptKillRequest {
        idempotency_key: "k1".into(),
        attempt: attempt.into(),
        surgery_id: surgery.into(),
        reason: "it hangs".into(),
    };
    assert_eq!(
        core.requests(),
        [
            format!("{:?}", killed("J-4/1", "S-2")),
            format!("{:?}", killed("J-5/1", "")),
        ]
    );
}

const END_RUNS: &str = "for p in /proc/[0-9]*; do timeout -s KILL 1 grep -sqz \
     '^FC_ATTEMPT=<work_root>:' $p/environ && kill -9 ${p#/proc/}; done";

fn out_of_reach(host: &str) -> String {
    format!(
        "The core cannot reach {host} any more. A run that is still there goes on and can push, \
         also after the end of its daemon. To end it, enrol the machine under a new name, and start \
         its daemon with that name, the new token and the same state_dir. Or stop the daemon and \
         run this there, with the work_root of its daemon.toml: {END_RUNS}"
    )
}

/// The command that the answer of a revoke gives, in the shell of a person.
#[test]
fn the_command_for_a_revoked_host_ends_the_runs_of_its_daemon_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = |name: &str| dir.path().join(name).display().to_string();
    let run = |marker: String| {
        let mut sleep = std::process::Command::new("sleep");
        sleep.arg("30").env("FC_ATTEMPT", marker).spawn().unwrap()
    };
    let mut its_own = run(format!("{}:J-1/a1", root("work")));
    let mut of_another = run(format!("{}:J-1/a1", root("work-2")));

    let command = END_RUNS.replace("<work_root>", &root("work"));
    std::process::Command::new("bash")
        .args(["-c", &command])
        .status()
        .unwrap();

    let other_goes_on = of_another.try_wait().unwrap().is_none();
    of_another.kill().unwrap();
    of_another.wait().unwrap();
    // By itself it ends after 30 s, with no signal.
    assert_eq!(its_own.wait().unwrap().signal(), Some(9));
    assert!(other_goes_on);
}

#[tokio::test]
async fn a_revoked_host_is_told_with_its_runs_and_its_usage_reports() {
    let core = serve().await;
    let revoke = |host| {
        [
            "--idem-key",
            "k1",
            "host",
            "revoke",
            host,
            "--reason",
            "old",
        ]
    };

    let of_a_surgery = [&revoke("h1")[..], &["--surgery", "S-2"]].concat();
    let busy = core.cli(&of_a_surgery).await.unwrap();
    let idle = core.cli(&revoke("h2")).await.unwrap();
    let last = core.cli(&revoke("h3")).await.unwrap();

    assert_eq!(
        busy,
        format!(
            "revoked h1 as event 17: ended with it: J-4/1, J-5/2. Their jobs start again on another \
             host. If nobody wants the task of one any more, as when its goal was withdrawn or its \
             option replaced, the core drops that task instead\n{}\nh1 alone reported the usage of \
             claude/a. Without a report nothing is launched on it, so enrol a host with \
             --usage-probe claude/a\n",
            out_of_reach("h1")
        )
    );
    assert_eq!(
        idle,
        format!(
            "revoked h2 as event 17: no run was on it\n{}\n",
            out_of_reach("h2")
        )
    );
    assert_eq!(
        last,
        format!(
            "revoked h3 as event 17: ended with it: J-6/1\n{}\nNo host is left, so nothing can \
             run until one is enrolled\n",
            out_of_reach("h3")
        )
    );
    let revoked = |host: &str, surgery: &str| pb::HostRevokeRequest {
        idempotency_key: "k1".into(),
        host_id: host.into(),
        surgery_id: surgery.into(),
        reason: "old".into(),
    };
    assert_eq!(
        core.requests(),
        [
            format!("{:?}", revoked("h1", "S-2")),
            format!("{:?}", revoked("h2", "")),
            format!("{:?}", revoked("h3", "")),
        ]
    );
}
