//! The `HostLink` server through a real `factory-core` process, called as a
//! daemon calls it: what `Register` and `Link` refuse, what a registration
//! answers, and how a session acks, replies to and ends on what it reads.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::*;
use fc_proto::hostlink::v1 as pb;
use fc_proto::hostlink::v1::host_link_client::HostLinkClient;
use pb::core_msg::Body as Cmd;
use pb::daemon_msg::Body;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};
use tonic::{Code, Request, Streaming};

const HOST: &str = "work-1";
const BOOT: &str = "boot-1";

/// A running core with the repo and one host enrolled, and the host's token.
async fn enrolled(host_add: &[&str]) -> (Harness, String) {
    let mut h = Harness::new().await;
    h.start(None).await;
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    let mut args = vec!["host", "add", HOST, "--tags", "linux"];
    args.extend_from_slice(host_add);
    let out = h.cli(&args).await.unwrap();
    let token = out
        .lines()
        .find_map(|l| l.strip_prefix("token (shown once): "))
        .expect("host add prints the token")
        .to_owned();
    (h, token)
}

async fn client(h: &Harness) -> HostLinkClient<Channel> {
    let tls = ClientTlsConfig::new()
        .ca_certificate(Certificate::from_pem(std::fs::read(h.ca()).unwrap()))
        .domain_name("127.0.0.1");
    let channel = Endpoint::from_shared(h.endpoint())
        .unwrap()
        .tls_config(tls)
        .unwrap()
        .connect()
        .await
        .unwrap();
    HostLinkClient::new(channel)
}

fn bearer<T>(body: T, token: &str) -> Request<T> {
    let mut request = Request::new(body);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    request
}

fn register_request() -> pb::RegisterRequest {
    pb::RegisterRequest {
        host_id: HOST.into(),
        daemon_version: "test".into(),
        protocol_major: 1,
        protocol_minor: 0,
        boot_id: BOOT.into(),
        tags: vec!["linux".into()],
        resources: Some(pb::Resources {
            cores: 8,
            ram_mb: 16_384,
            disk_gb_free: 100,
            disk_gb_total: 200,
        }),
        properties: Some(pb::HostProperties::default()),
        runtimes: vec![pb::RuntimeInfo {
            runtime: "fake".into(),
            version: "1".into(),
            available: true,
            slots: 1,
            probe_detail: String::new(),
        }],
        ..pb::RegisterRequest::default()
    }
}

/// The code and message of a refusal.
fn refusal<T: std::fmt::Debug>(result: Result<T, tonic::Status>) -> (Code, String) {
    let status = result.expect_err("the call is refused");
    (status.code(), status.message().to_owned())
}

/// The core's side of a linked session: what the test sends, and what the
/// core answers.
struct Session {
    out: mpsc::Sender<pb::DaemonMsg>,
    inbound: Streaming<pb::CoreMsg>,
}

impl Session {
    async fn send(&self, seq: u64, body: Option<Body>) {
        self.send_as(BOOT, seq, body).await;
    }

    async fn send_as(&self, boot_id: &str, seq: u64, body: Option<Body>) {
        self.out
            .send(pb::DaemonMsg {
                boot_id: boot_id.into(),
                seq,
                ts_host: None,
                body,
            })
            .await
            .unwrap();
    }

    /// The core's next message, or the status the stream ended with.
    async fn next(&mut self) -> Result<Option<pb::CoreMsg>, tonic::Status> {
        tokio::time::timeout(Duration::from_secs(30), self.inbound.message())
            .await
            .expect("the core answers within 30 s")
    }
}

/// Registers with `request` and links under the epoch the core gave.
async fn link(
    client: &mut HostLinkClient<Channel>,
    token: &str,
    request: pb::RegisterRequest,
) -> (pb::RegisterReply, Session) {
    let reply = client
        .register(bearer(request, token))
        .await
        .unwrap()
        .into_inner();
    let (out, rx) = mpsc::channel(16);
    let mut req = bearer(ReceiverStream::new(rx), token);
    req.metadata_mut().insert(
        "x-session-epoch",
        reply.session_epoch.to_string().parse().unwrap(),
    );
    let inbound = client.link(req).await.unwrap().into_inner();
    (reply, Session { out, inbound })
}

fn heartbeat() -> Body {
    Body::Heartbeat(pb::Heartbeat::default())
}

fn ack(seq: u64) -> pb::CoreMsg {
    pb::CoreMsg {
        cmd_seq: 0,
        body: Some(Cmd::Ack(pb::Ack {
            boot_id: BOOT.into(),
            seq,
        })),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn register_refuses_a_caller_without_a_token_of_this_host() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;

    let unauthenticated = client.register(Request::new(register_request())).await;
    assert_eq!(
        refusal(unauthenticated),
        (
            Code::Unauthenticated,
            "authorization: Bearer <token> is required".into()
        )
    );
    let revoked = client
        .register(bearer(register_request(), "fch_not_a_token"))
        .await;
    assert_eq!(
        refusal(revoked),
        (
            Code::Unauthenticated,
            "unknown or revoked host token".into()
        )
    );
    let other_host = pb::RegisterRequest {
        host_id: "work-2".into(),
        ..register_request()
    };
    assert_eq!(
        refusal(client.register(bearer(other_host, &token)).await),
        (
            Code::PermissionDenied,
            "this token is enrolled for work-1, not work-2".into()
        )
    );
    let newer = pb::RegisterRequest {
        protocol_major: 2,
        ..register_request()
    };
    assert_eq!(
        refusal(client.register(bearer(newer, &token)).await),
        (
            Code::FailedPrecondition,
            "protocol major 2 is not supported; the core speaks 1".into()
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn register_refuses_a_boot_id_that_cannot_be_a_key_segment() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;

    let slashed = pb::RegisterRequest {
        boot_id: "boot/1".into(),
        ..register_request()
    };
    assert_eq!(
        refusal(client.register(bearer(slashed, &token)).await),
        (
            Code::InvalidArgument,
            r#"boot_id "boot/1" must be letters, digits, '-', '_' or '.'"#.into()
        )
    );
    let slashed_cursor = pb::RegisterRequest {
        spool: vec![pb::SpoolCursor {
            boot_id: "old/boot".into(),
            last_seq: 3,
        }],
        ..register_request()
    };
    assert_eq!(
        refusal(client.register(bearer(slashed_cursor, &token)).await),
        (
            Code::InvalidArgument,
            r#"boot_id "old/boot" must be letters, digits, '-', '_' or '.'"#.into()
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registration_answers_the_epoch_knobs_cursors_and_probe_pool() {
    let (h, token) = enrolled(&["--usage-probe", "pool-a"]).await;
    let mut client = client(&h).await;

    let request = pb::RegisterRequest {
        spool: vec![pb::SpoolCursor {
            boot_id: BOOT.into(),
            last_seq: 5,
        }],
        last_cmd_seq_applied: 4,
        ..register_request()
    };
    let (first, mut session) = link(&mut client, &token, request.clone()).await;
    assert_eq!(
        first,
        pb::RegisterReply {
            session_epoch: first.session_epoch,
            heartbeat_s: 10,
            lease_ttl_s: 30,
            acked: vec![pb::SpoolCursor {
                boot_id: BOOT.into(),
                last_seq: 0,
            }],
            resend_cmds_from: 4,
            dispositions: vec![],
            usage_probe_pool: "pool-a".into(),
        }
    );

    // Each message is committed under its key and acked; the cursor the
    // next registration gets back is the last seq committed.
    session.send(1, Some(heartbeat())).await;
    assert_eq!(session.next().await.unwrap(), Some(ack(1)));
    session.send(2, Some(heartbeat())).await;
    assert_eq!(session.next().await.unwrap(), Some(ack(2)));

    let (second, mut old) = (
        client
            .register(bearer(request, &token))
            .await
            .unwrap()
            .into_inner(),
        session,
    );
    assert_eq!(
        (second.session_epoch, second.acked),
        (
            first.session_epoch + 1,
            vec![pb::SpoolCursor {
                boot_id: BOOT.into(),
                last_seq: 2,
            }]
        )
    );
    // The newer session ends the older one.
    assert_eq!(old.next().await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn link_refuses_a_missing_or_stale_session_epoch() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let reply = client
        .register(bearer(register_request(), &token))
        .await
        .unwrap()
        .into_inner();

    let (_out, rx) = mpsc::channel::<pb::DaemonMsg>(1);
    let unauthenticated = client.link(Request::new(ReceiverStream::new(rx))).await;
    assert_eq!(
        refusal(unauthenticated),
        (
            Code::Unauthenticated,
            "authorization: Bearer <token> is required".into()
        )
    );
    let (_out, rx) = mpsc::channel::<pb::DaemonMsg>(1);
    let no_epoch = client.link(bearer(ReceiverStream::new(rx), &token)).await;
    assert_eq!(
        refusal(no_epoch),
        (Code::InvalidArgument, "x-session-epoch is required".into())
    );
    let (_out, rx) = mpsc::channel::<pb::DaemonMsg>(1);
    let mut stale = bearer(ReceiverStream::new(rx), &token);
    let epoch = reply.session_epoch + 1;
    stale
        .metadata_mut()
        .insert("x-session-epoch", epoch.to_string().parse().unwrap());
    assert_eq!(
        refusal(client.link(stale).await),
        (
            Code::FailedPrecondition,
            format!("session epoch {epoch} is not the current one: register again")
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_core_cannot_read_ends_the_session() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;

    let (_, mut session) = link(&mut client, &token, register_request()).await;
    session.send_as("boot/1", 1, Some(heartbeat())).await;
    assert_eq!(
        refusal(session.next().await),
        (
            Code::InvalidArgument,
            r#"boot_id "boot/1" must be letters, digits, '-', '_' or '.'"#.into()
        )
    );

    let (_, mut session) = link(&mut client, &token, register_request()).await;
    session.send(1, None).await;
    assert_eq!(
        refusal(session.next().await),
        (Code::InvalidArgument, "a DaemonMsg without a body".into())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_update_is_answered_before_its_ack() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;

    let update = pb::BriefUpdate {
        job_id: "J-9".into(),
        attempt: 1,
        request_id: "boot-1-1".into(),
        ops: vec![pb::BriefOp {
            op: pb::brief_op::Op::Set as i32,
            field: "next_step".into(),
            value_json: r#""run the tests""#.into(),
        }],
    };
    session.send(1, Some(Body::BriefUpdate(update))).await;
    assert_eq!(
        session.next().await.unwrap(),
        Some(pb::CoreMsg {
            cmd_seq: 0,
            body: Some(Cmd::BriefReply(pb::BriefUpdateReply {
                request_id: "boot-1-1".into(),
                ok: false,
                errors: vec!["J-9/1 may not write brief ".into()],
                directives: vec![],
            })),
        })
    );
    assert_eq!(session.next().await.unwrap(), Some(ack(1)));
}
