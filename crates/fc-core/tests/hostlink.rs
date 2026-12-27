//! The `HostLink` server through a real `factory-core` process, called as a
//! daemon calls it: what `Register` and `Link` refuse, what a registration
//! answers, and how a session acks, replies to and ends on what it reads.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;
#[expect(dead_code, reason = "each test binary uses part of this shared module")]
#[path = "../../fc-domain/tests/common/decisions.rs"]
mod decisions;

use common::*;
use fc_domain::model::{ReviewSubject, Taskless, TasklessWork, Tier, Work};
use fc_domain::payload::JobCreated;
use fc_domain::{AttemptRef, JobId, knobs};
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
    enrolled_with("", host_add).await
}

/// As `enrolled`, with `config` at the end of the core's config.
async fn enrolled_with(config: &str, host_add: &[&str]) -> (Harness, String) {
    let mut h = Harness::with_config(CI, config).await;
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
        protocol_minor: 4,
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

    /// The core's next `n` messages, in a fixed order: an ack and the
    /// command a message causes can arrive either way round.
    async fn take(&mut self, n: usize) -> Vec<pb::CoreMsg> {
        let mut got = Vec::new();
        for _ in 0..n {
            let next = tokio::time::timeout(Duration::from_secs(30), self.inbound.message()).await;
            let Ok(Ok(Some(msg))) = next else {
                panic!("after {got:?} the core sent no message, but {next:?}");
            };
            got.push(msg);
        }
        got.sort_by_key(|m| format!("{m:?}"));
        got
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
    let session = open(client, token, reply.session_epoch).await;
    (reply, session)
}

/// Links a session registered under `epoch`.
async fn open(client: &mut HostLinkClient<Channel>, token: &str, epoch: u64) -> Session {
    let (out, rx) = mpsc::channel(16);
    let mut req = bearer(ReceiverStream::new(rx), token);
    req.metadata_mut()
        .insert("x-session-epoch", epoch.to_string().parse().unwrap());
    let inbound = client.link(req).await.unwrap().into_inner();
    Session { out, inbound }
}

/// Enrols one more host and links a session of it; also returns the
/// host's token and the session's epoch.
async fn other_host_linked(
    h: &Harness,
    client: &mut HostLinkClient<Channel>,
    name: &str,
) -> (Session, String, u64) {
    let out = h
        .cli(&["host", "add", name, "--tags", "linux"])
        .await
        .unwrap();
    let token = out
        .lines()
        .find_map(|l| l.strip_prefix("token (shown once): "))
        .expect("host add prints the token");
    let request = pb::RegisterRequest {
        host_id: name.into(),
        ..register_request()
    };
    let (reply, session) = link(client, token, request).await;
    (session, token.to_owned(), reply.session_epoch)
}

async fn other_host(h: &Harness, client: &mut HostLinkClient<Channel>, name: &str) -> Session {
    other_host_linked(h, client, name).await.0
}

fn heartbeat() -> Body {
    Body::Heartbeat(pb::Heartbeat::default())
}

fn ack(seq: u64) -> pb::CoreMsg {
    ack_as(BOOT, seq)
}

fn ack_as(boot_id: &str, seq: u64) -> pb::CoreMsg {
    pb::CoreMsg {
        cmd_seq: 0,
        body: Some(Cmd::Ack(pb::Ack {
            boot_id: boot_id.into(),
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

/// Its session ends without a message of the daemon, and its token opens nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_host_loses_its_session_and_its_token() {
    let (mut h, token) = enrolled(&[]).await;
    let mut linked = client(&h).await;
    let (reply, mut session) = link(&mut linked, &token, register_request()).await;

    let revoke = ["host", "revoke", HOST, "--reason", "it is sold"];
    h.cli_with("user.token", &revoke).await.unwrap();

    assert_eq!(session.next().await.unwrap(), None);
    let unknown = (
        Code::Unauthenticated,
        "unknown or revoked host token".to_owned(),
    );
    let registered = linked.register(bearer(register_request(), &token)).await;
    assert_eq!(refusal(registered), unknown);
    let (_out, rx) = mpsc::channel::<pb::DaemonMsg>(1);
    let mut again = bearer(ReceiverStream::new(rx), &token);
    let epoch = reply.session_epoch.to_string().parse().unwrap();
    again.metadata_mut().insert("x-session-epoch", epoch);
    assert_eq!(refusal(linked.link(again).await), unknown);

    // A core that starts again has not forgotten it.
    h.stop().await;
    h.start(None).await;
    let mut linked = client(&h).await;
    let registered = linked.register(bearer(register_request(), &token)).await;
    assert_eq!(refusal(registered), unknown);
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

/// J124: a session that ended on such a message never acked it, so the
/// daemon replayed it from its spool on every reconnect and nothing behind
/// it was ever read.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_core_cannot_read_is_recorded_as_refused_and_acked() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let no_kind = Body::RuntimeEvent(pb::RuntimeEvent {
        job_id: "J-5".into(),
        attempt: 1,
        job_seq: 1,
        kind: None,
    });

    session.send(1, None).await;
    session.send(2, Some(no_kind)).await;
    session.send_as("boot/1", 3, Some(heartbeat())).await;
    session.send(1, None).await;
    session.send(4, Some(heartbeat())).await;
    let sample = pb::UsageSample {
        pool: "made-up".into(),
        ..pb::UsageSample::default()
    };
    session.send(5, Some(Body::UsageSample(sample))).await;

    assert_eq!(
        session.take(6).await,
        [ack(1), ack(1), ack(2), ack(4), ack(5), ack_as("boot/1", 3)]
    );
    let refused: Vec<(Option<String>, fc_domain::Actor, fc_domain::EventBody)> = h
        .events()
        .await
        .into_iter()
        .filter(|e| matches!(e.body, fc_domain::EventBody::InputRefused(_)))
        .map(|e| (e.idem_key, e.actor, e.body))
        .collect();
    let refusal = |key: Option<&str>, reason: &str| {
        (
            key.map(str::to_owned),
            fc_domain::Actor::Daemon(HOST.into()),
            fc_domain::EventBody::InputRefused(fc_domain::payload::InputRefused {
                input: "DaemonMsg of work-1".into(),
                reason: reason.into(),
            }),
        )
    };
    assert_eq!(
        refused,
        [
            refusal(Some("work-1/boot-1/1"), "a DaemonMsg without a body"),
            refusal(Some("work-1/boot-1/2"), "a RuntimeEvent without a kind"),
            refusal(
                None,
                r#"boot_id "boot/1" must be letters, digits, '-', '_' or '.'"#
            ),
            refusal(
                Some("work-1/boot-1/5"),
                "a usage pool that neither the config nor `core host add` names"
            ),
        ]
    );
}

/// F5-J53, issue 56. A daemon without the size check sends what its spool
/// holds. The core ended the session on a message over 4 MiB, unacked, and
/// the daemon sent it first again in every later session.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_over_the_daemons_limit_is_made_to_fit_recorded_and_acked() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let result = Body::Result(pb::Result {
        job_id: "J-5".into(),
        attempt: 1,
        payload_json: vec![b'x'; 5_400_000],
        ..pb::Result::default()
    });
    let paths = Body::CleanupDone(pb::CleanupDone {
        removed: vec!["p".repeat(200); 8_004],
        ..pb::CleanupDone::default()
    });

    session.send(1, Some(result)).await;
    session.send(2, Some(paths)).await;
    session.send(3, Some(heartbeat())).await;

    assert_eq!(session.take(3).await, [ack(1), ack(2), ack(3)]);
    let recorded: Vec<(Option<String>, String)> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            let said = if let fc_domain::EventBody::DeathReported(death) = &e.body {
                format!(
                    "{} died {:?}: {:?}",
                    death.at, death.cause, death.schema_errors
                )
            } else if let fc_domain::EventBody::InputRefused(refused) = &e.body {
                refused.reason.clone()
            } else {
                return None;
            };
            Some((e.idem_key, said))
        })
        .collect();
    assert_eq!(
        recorded,
        [
            (
                Some("work-1/boot-1/1".to_owned()),
                "J-5/1 died InvalidResult: [\"the result is left out: its message was 5400028 \
                 bytes, and one message carries at most 1048576\"]"
                    .to_owned()
            ),
            (
                Some("work-1/boot-1/2".to_owned()),
                "a DaemonMsg of 1624827 bytes, and one message carries at most 1048576: its body \
                 is left out"
                    .to_owned()
            ),
        ]
    );
}

/// A boot id is part of the key that the store indexes, and Postgres takes
/// no index entry over a third of a page. The insert failed, and a failed
/// store ends the core (J88): one message of one daemon stopped everything.
#[tokio::test(flavor = "multi_thread")]
async fn a_boot_id_too_long_for_a_key_is_refused_without_its_text_and_the_core_goes_on() {
    let (mut h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let (long, longest) = ("b".repeat(129), "b".repeat(1_500_000));

    session.send_as(&long, 1, Some(heartbeat())).await;
    session.send_as(&longest, 2, Some(heartbeat())).await;
    session.send(3, Some(heartbeat())).await;

    assert_eq!(
        session.take(3).await,
        sorted(vec![ack(3), ack_as(&long, 1), ack_as(&longest, 2)])
    );
    assert!(!h.exited(), "{}", h.log());
    let refused: Vec<(Option<String>, String)> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            let fc_domain::EventBody::InputRefused(refused) = e.body else {
                return None;
            };
            Some((e.idem_key, refused.reason))
        })
        .collect();
    assert_eq!(
        refused,
        [
            (
                None,
                "boot_id of 129 bytes: a key segment has at most 128".to_owned()
            ),
            (
                None,
                "boot_id of 1500000 bytes: a key segment has at most 128".to_owned()
            ),
        ]
    );
    assert!(
        !h.log().contains("bbbbbbbb"),
        "the log quotes the boot id: {} bytes",
        h.log().len()
    );
}

/// What stays of issue 56: gRPC ends the stream on a message over the limit
/// of the reader, and names no message, so the core cannot ack it. Only a
/// daemon without the size check sends one. It is told why.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_over_what_the_core_reads_ends_the_session_with_both_sizes() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let reject = Body::Reject(pb::Reject {
        detail: "x".repeat(17_000_000),
        ..pb::Reject::default()
    });

    session.send(1, Some(reject)).await;

    let status = session.next().await.expect_err("the session ends");
    assert_eq!(
        (status.code(), status.message()),
        (
            Code::OutOfRange,
            "Error, decoded message length too large: found 17000020 bytes, the limit is: \
             16777216 bytes"
        )
    );
    assert!(
        h.log().contains(
            "factory-core: the session of work-1 ends on what it sent: Error, decoded message \
             length too large: found 17000020 bytes, the limit is: 16777216 bytes"
        ),
        "{}",
        h.log()
    );
}

/// A connection that breaks also ends the stream on a status, and some of
/// those are `Internal` too. Only gRPC's own verdict on a message is about
/// what the daemon sent, and it has no source.
#[test]
fn only_a_verdict_of_grpc_on_a_message_is_laid_to_what_the_daemon_sent() {
    let host = fc_domain::HostId::from(HOST);
    let said = |status| fc_core::hostlink::unreadable_message(&host, &status);
    assert_eq!(
        said(tonic::Status::out_of_range(
            "found 17 bytes, the limit is: 16 bytes"
        )),
        Some(
            "the session of work-1 ends on what it sent: found 17 bytes, the limit is: 16 bytes"
                .to_owned()
        )
    );
    assert_eq!(
        said(tonic::Status::internal("invalid string value")),
        Some("the session of work-1 ends on what it sent: invalid string value".to_owned())
    );
    let broken = |mut status: tonic::Status| {
        status.set_source(std::sync::Arc::new(std::io::Error::other("the transport")));
        status
    };
    // A daemon that is killed ends its stream like this (measured).
    let killed = tonic::Status::unknown("h2 protocol error: error reading a body from connection");
    assert_eq!(said(broken(killed)), None);
    // A stream that the peer reset without a status.
    let reset = tonic::Status::internal("h2 protocol error: stream error received");
    assert_eq!(said(broken(reset)), None);
    assert_eq!(said(tonic::Status::unknown("broken pipe")), None);
    assert_eq!(said(tonic::Status::cancelled("the daemon hung up")), None);
}

/// A `DaemonMsg` whose `boot_id` is any bytes: what a broken daemon sends.
#[derive(Clone, PartialEq, prost::Message)]
struct RawDaemonMsg {
    #[prost(bytes = "vec", tag = "1")]
    boot_id: Vec<u8>,
}

/// gRPC ends the stream on a message that does not decode, as on one that
/// is too large. The session ended with no trace on either side.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_does_not_decode_ends_the_session_and_both_sides_are_told() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let reply = client
        .register(bearer(register_request(), &token))
        .await
        .unwrap()
        .into_inner();
    let channel = Endpoint::from_shared(h.endpoint())
        .unwrap()
        .tls_config(
            ClientTlsConfig::new()
                .ca_certificate(Certificate::from_pem(std::fs::read(h.ca()).unwrap()))
                .domain_name("127.0.0.1"),
        )
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut raw = tonic::client::Grpc::new(channel);
    raw.ready().await.unwrap();
    let (out, rx) = mpsc::channel(4);
    let mut request = bearer(ReceiverStream::new(rx), &token);
    request
        .metadata_mut()
        .insert("x-session-epoch", reply.session_epoch.into());
    let mut inbound = raw
        .streaming(
            request,
            "/factory.hostlink.v1.HostLink/Link".parse().unwrap(),
            tonic_prost::ProstCodec::<RawDaemonMsg, pb::CoreMsg>::default(),
        )
        .await
        .unwrap()
        .into_inner();

    out.send(RawDaemonMsg {
        boot_id: vec![0xff, 0xfe],
    })
    .await
    .unwrap();

    let reason = "failed to decode Protobuf message: DaemonMsg.boot_id: invalid string value: \
                  data is not UTF-8 encoded";
    let status = tokio::time::timeout(Duration::from_secs(30), inbound.message())
        .await
        .expect("the core answers within 30 s")
        .expect_err("the session ends");
    assert_eq!((status.code(), status.message()), (Code::Internal, reason));
    assert!(
        h.log().contains(&format!(
            "factory-core: the session of work-1 ends on what it sent: {reason}"
        )),
        "{}",
        h.log()
    );
}

/// The server read a body of up to 16 MiB and then looked at the token.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_an_enrolled_token_is_refused_before_its_body_is_read() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let too_large = || pb::RegisterRequest {
        daemon_version: "x".repeat(17_000_000),
        ..register_request()
    };

    assert_eq!(
        refusal(
            client
                .register(bearer(too_large(), "fch_not_enrolled"))
                .await
        ),
        (
            Code::Unauthenticated,
            "unknown or revoked host token".into()
        )
    );
    assert_eq!(
        refusal(client.register(Request::new(too_large())).await),
        (
            Code::Unauthenticated,
            "authorization: Bearer <token> is required".into()
        )
    );
    // The body of an enrolled host is read, and this one is over the limit.
    assert_eq!(
        refusal(client.register(bearer(too_large(), &token)).await).0,
        Code::OutOfRange
    );
}

/// `levels` arrays, one in the other.
fn nested(levels: usize) -> String {
    ["[".repeat(levels), "]".repeat(levels)].concat()
}

fn set_next_step(value_json: String) -> Body {
    Body::BriefUpdate(pb::BriefUpdate {
        job_id: "J-5".into(),
        attempt: 1,
        request_id: "boot-1-1".into(),
        ops: vec![pb::BriefOp {
            op: pb::brief_op::Op::Set as i32,
            field: "next_step".into(),
            value_json,
        }],
    })
}

/// Issue 62. `serde_json` reads 127 levels, and the event that holds the value
/// adds its own. The store could not read such an event back: the message sent
/// again ended the core, and so did each start on that log.
#[tokio::test(flavor = "multi_thread")]
async fn json_nested_too_deep_is_refused_and_acked_and_the_core_starts_again() {
    let (mut h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let result = |levels| {
        Some(Body::Result(pb::Result {
            job_id: "J-5".into(),
            attempt: 1,
            payload_json: nested(levels).into_bytes(),
            ..pb::Result::default()
        }))
    };

    for (seq, body) in [
        (1, result(127)),
        (2, Some(set_next_step(nested(127)))),
        (3, result(64)),
        (4, Some(set_next_step(nested(64)))),
    ] {
        session.send(seq, body.clone()).await;
        session.send(seq, body).await;
    }

    let mut acked = Vec::new();
    let mut replies = Vec::new();
    while acked.len() < 8 {
        match session.next().await.unwrap().unwrap().body {
            Some(Cmd::Ack(ack)) => acked.push(ack.seq),
            Some(Cmd::BriefReply(reply)) => replies.push((reply.ok, reply.errors)),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(acked, [1, 1, 2, 2, 3, 3, 4, 4]);
    let too_deep = "brief op next_step: the value is nested 127 levels deep, and JSON of at most \
                    64 levels is carried";
    let not_its_own = "J-5/1 may not write brief ";
    assert_eq!(
        replies,
        [too_deep, too_deep, not_its_own, not_its_own].map(|error| (false, vec![error.to_owned()]))
    );
    let deaths: Vec<_> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            let fc_domain::EventBody::DeathReported(death) = e.body else {
                return None;
            };
            Some((e.idem_key, death.cause, death.schema_errors))
        })
        .collect();
    assert_eq!(
        deaths,
        [(
            Some("work-1/boot-1/1".to_owned()),
            fc_domain::model::Cause::InvalidResult,
            vec![
                "the result is nested 127 levels deep, and JSON of at most 64 levels is carried"
                    .to_owned()
            ]
        )]
    );
    h.stop().await;
    h.start(None).await;
    assert!(!h.exited(), "{}", h.log());
}

/// The errors quote the value, so the rules must see it as a replay does.
#[tokio::test(flavor = "multi_thread")]
async fn a_number_in_a_brief_update_of_a_live_run_replays() {
    let (mut h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    h.cli(TASK_ADD).await.unwrap();
    let assign = loop {
        if let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body {
            break assign;
        }
    };
    let (job_id, attempt) = (assign.job_id, assign.attempt);
    let Body::BriefUpdate(update) = set_next_step("1e16".into()) else {
        unreachable!("it is a brief update")
    };

    for (seq, body) in [
        (
            1,
            Body::Accept(pb::Accept {
                job_id: job_id.clone(),
                attempt,
            }),
        ),
        (
            2,
            Body::Started(pb::Started {
                job_id: job_id.clone(),
                attempt,
                ..pb::Started::default()
            }),
        ),
        (
            3,
            Body::BriefUpdate(pb::BriefUpdate {
                job_id,
                attempt,
                ..update
            }),
        ),
    ] {
        session.send(seq, Some(body)).await;
    }
    let errors = loop {
        if let Some(Cmd::BriefReply(reply)) = session.next().await.unwrap().unwrap().body {
            break reply.errors;
        }
    };

    assert_eq!(
        errors,
        ["next_step: invalid type: integer `10000000000000000`, expected a string"]
    );
    h.stop().await;
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// The store indexes the key of a command. The index refuses a long one that
/// does not compress, which failed the store and ended the core.
#[tokio::test(flavor = "multi_thread")]
async fn an_operators_key_or_host_name_that_is_too_long_is_refused_and_the_core_lives() {
    let (mut h, _) = enrolled(&[]).await;
    let mut bits = 1_u64;
    let key: String = std::iter::repeat_with(|| {
        bits = bits.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        char::from(b'a' + u8::try_from((bits >> 40) % 26).unwrap())
    })
    .take(4_000)
    .collect();
    let commands: [&[&str]; 9] = [
        &TASK_ADD[..TASK_ADD.len() - 2],
        &[
            "repo",
            "add",
            "acme/gadgets",
            "--integration-branch",
            "main",
        ],
        &["host", "add", "work-2"],
        &["task", "unstick", "T-1", "--reason", "go on"],
        &["task", "drop", "T-1", "--reason", "no use"],
        &["task", "remove-dep", "T-1", "T-2"],
        &["effect", "retry", "--reason", "try again"],
        &[
            "stop", "set", "--scope", "hard", "--until", "2h", "--reason", "rest",
        ],
        &["stop", "clear", "--scope", "hard"],
    ];

    let invalid = |why: &str| {
        Err(format!(
            "code: 'Client specified an invalid argument', message: \"{why}\""
        ))
    };
    for command in commands {
        assert_eq!(
            h.cli_with("user.token", &[command, &["--idem-key", &key]].concat())
                .await,
            invalid("an idempotency key has at most 128 bytes, and this one has 4000"),
            "{command:?}"
        );
    }
    assert_eq!(
        h.cli(&["host", "add", &key[..129]]).await,
        invalid("a host name has at most 128 bytes, and this one has 129")
    );
    h.cli(&["host", "add", &key[..128], "--idem-key", &key[..128]])
        .await
        .unwrap();
    assert!(!h.exited(), "{}", h.log());
}

/// Issue 62. The key of the message was stored, and the next `Register` that
/// named its boot id ended the core: `bigint out of range`.
#[tokio::test(flavor = "multi_thread")]
async fn a_seq_over_the_signed_range_makes_no_key_and_the_host_registers_again() {
    let (mut h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let highest = i64::MAX.unsigned_abs();

    session.send(7, Some(heartbeat())).await;
    session.send(u64::MAX, Some(heartbeat())).await;
    session.send(highest + 1, Some(heartbeat())).await;

    assert_eq!(
        session.take(3).await,
        sorted(vec![ack(7), ack(u64::MAX), ack(highest + 1)])
    );
    let again = pb::RegisterRequest {
        spool: vec![pb::SpoolCursor {
            boot_id: BOOT.into(),
            last_seq: 7,
        }],
        ..register_request()
    };
    let (reply, mut session) = link(&mut client, &token, again).await;
    assert_eq!(
        reply.acked,
        [pb::SpoolCursor {
            boot_id: BOOT.into(),
            last_seq: 7
        }]
    );
    session.send(highest, Some(heartbeat())).await;
    assert_eq!(session.take(1).await, [ack(highest)]);
    assert!(!h.exited(), "{}", h.log());
    let refused: Vec<_> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            let fc_domain::EventBody::InputRefused(refused) = e.body else {
                return None;
            };
            Some((e.idem_key, refused.reason))
        })
        .collect();
    assert_eq!(
        refused,
        [(); 2].map(|()| (
            None,
            "the seq is over 9223372036854775807, the highest that the core counts to".to_owned()
        ))
    );
}

/// The rules see a number of a run before the store does, and a replay sees it
/// after. `jsonb` gives some of them back in another form.
#[tokio::test(flavor = "multi_thread")]
async fn a_number_of_a_run_is_recorded_as_the_store_gives_it_back() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let numbers = "[0, 10000000000000001, 1.0, -0.0, 0.1, 5e-324, 9999999999999998.0, 1e16, -1e16, \
                   9.223372036854775807e18, -9.3e18, 1.8446744073709551e19, 1.9e19, \
                   1.7976931348623157e308, 18446744073709551615, {\"a\": -1e17}]";
    let sent = pb::Result {
        job_id: "J-5".into(),
        attempt: 1,
        payload_json: numbers.as_bytes().to_vec(),
        ..pb::Result::default()
    };

    session.send(1, Some(Body::Result(sent.clone()))).await;
    assert_eq!(session.next().await.unwrap(), Some(ack(1)));

    let msg = pb::DaemonMsg {
        body: Some(Body::Result(sent)),
        ..pb::DaemonMsg::default()
    };
    let read = fc_core::convert::daemon_event(&HOST.into(), &fc_domain::State::default(), msg);
    let recorded = h
        .events()
        .await
        .into_iter()
        .map(|e| e.body)
        .find(|body| matches!(body, fc_domain::EventBody::ResultReceived(_)));
    let Some(fc_domain::EventBody::ResultReceived(result)) = &recorded else {
        panic!("{recorded:?}");
    };
    assert_eq!(
        result.payload.to_string(),
        "[0,10000000000000001,1.0,0.0,0.1,5e-324,9999999999999998.0,10000000000000000,-10000000000000000,\
         9223372036854776000,-9.3e+18,1.8446744073709552e+19,1.9e+19,1.7976931348623157e+308,\
         18446744073709551615,{\"a\":-100000000000000000}]"
    );
    assert_eq!(read, Ok(recorded));
}

/// The spool keeps a message whose `seq` makes no key, so its ack says nothing
/// about a result that the daemon still holds.
#[tokio::test(flavor = "multi_thread")]
async fn a_seq_that_makes_no_key_does_not_end_the_wait_for_a_finished_run() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    h.cli(TASK_ADD).await.unwrap();
    let assign = loop {
        if let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body {
            break assign;
        }
    };
    let finished = pb::RegisterRequest {
        finished: vec![pb::FinishedAttempt {
            job_id: assign.job_id,
            attempt: assign.attempt,
            boot_id: BOOT.into(),
            seq: 5,
        }],
        ..register_request()
    };
    let (_, mut session) = link(&mut client, &token, finished).await;

    session.send(u64::MAX, Some(heartbeat())).await;

    while session.next().await.unwrap().unwrap() != ack(u64::MAX) {}
    assert!(!types(&h.events().await).contains(&"host.spool_acked"));
}

/// `core status` lists every alert, and gRPC carries at most 4 MiB of them.
#[tokio::test(flavor = "multi_thread")]
async fn refusals_without_end_leave_a_short_status() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;

    for seq in 1..=12_u8 {
        let job_id = format!("{seq}{}", "x".repeat(900_000));
        let accept = pb::Accept { job_id, attempt: 1 };
        session.send(seq.into(), Some(Body::Accept(accept))).await;
        assert_eq!(session.next().await.unwrap(), Some(ack(seq.into())));
    }

    let status = h.cli(&["status"]).await.unwrap();
    let alerts: Vec<&str> = status
        .lines()
        .filter(|line| line.starts_with("alert input-refused "))
        .collect();
    assert_eq!(alerts.len(), 10, "{status}");
    assert!(alerts.iter().all(|line| line.len() < 1_000), "{status}");
}

/// Postgres takes no array over 256 MiB, and an entry without a byte of its own
/// in the message takes about 90 in the store.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_with_too_much_in_it_is_refused_and_the_core_lives() {
    let (mut h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let registers = |count| pb::RegisterRequest {
        runtimes: vec![pb::RuntimeInfo::default(); count],
        ..register_request()
    };

    let too_large = client.register(bearer(registers(600_000), &token)).await;
    // As large as a Register can be, so the next rule reads it.
    let largest = client.register(bearer(registers(524_264), &token)).await;
    let too_many = client.register(bearer(registers(1_001), &token)).await;
    let beat = pb::Heartbeat {
        load: None,
        runtimes: vec![pb::RuntimeInfo::default(); 500_000],
    };
    session.send(1, Some(Body::Heartbeat(beat))).await;
    let acked = session.next().await.unwrap();

    assert_eq!(
        refusal(too_large),
        (
            Code::InvalidArgument,
            "the Register is 1200048 bytes, and one of at most 1048576 bytes is read".into()
        )
    );
    assert_eq!(
        refusal(largest).1,
        "524264 runtimes are named, and one message names at most 1000"
    );
    assert_eq!(
        refusal(too_many),
        (
            Code::InvalidArgument,
            "1001 runtimes are named, and one message names at most 1000".into()
        )
    );
    assert_eq!(acked, Some(ack(1)));
    assert!(types(&h.events().await).contains(&"input.refused"));
    assert!(!h.exited(), "{}", h.log());
}

/// Issue 62. The conversion overflowed, which ended the session of a debug
/// build without an ack.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_with_an_extreme_host_time_is_acked() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;

    for (seq, seconds) in [(1, i64::MAX), (2, i64::MIN)] {
        let msg = pb::DaemonMsg {
            boot_id: BOOT.into(),
            seq,
            ts_host: Some(prost_types::Timestamp { seconds, nanos: 0 }),
            body: Some(heartbeat()),
        };
        session.out.send(msg).await.unwrap();
        assert_eq!(session.next().await.unwrap(), Some(ack(seq)));
    }
}

/// F5-J53, an open end. The remote of a repo is the one text of an `Assign`
/// that the core takes from its config and not from the state.
#[tokio::test(flavor = "multi_thread")]
async fn an_assign_over_what_a_daemon_reads_is_named_in_the_cores_log() {
    let remote = format!("[remotes]\n\"{REPO}\" = \"/{}\"\n", "r".repeat(17_000_000));
    let (h, token) = enrolled_with(&remote, &[]).await;
    h.cli(TASK_ADD).await.unwrap();
    let mut client = client(&h).await;
    let (_, _session) = link(&mut client, &token, register_request()).await;

    let named = |log: &str| -> Vec<String> {
        log.lines()
            .filter(|line| line.contains("the Assign of "))
            .map(str::to_owned)
            .collect()
    };
    for _ in 0..600 {
        if !named(&h.log()).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let lines = named(&h.log());
    let [line] = lines.as_slice() else {
        panic!("not one line names the Assign: {lines:?}");
    };
    let job_id = h
        .events()
        .await
        .into_iter()
        .find_map(|e| {
            let fc_domain::EventBody::JobCreated(job) = e.body else {
                return None;
            };
            Some(job.job_id)
        })
        .unwrap();
    // The prompt and the token come on top of the 17 MB of the remote.
    let bytes: usize = line
        .split(' ')
        .find_map(|word| word.parse().ok())
        .unwrap_or_default();
    assert!((17_000_000..17_100_000).contains(&bytes), "{line}");
    assert_eq!(
        *line,
        format!(
            "factory-core: the Assign of {job_id}/1 is {bytes} bytes, and a daemon reads at most \
             16777216: every session of work-1 ends on it"
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_closes_its_stream_ends_the_session() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    session.send(1, Some(heartbeat())).await;
    assert_eq!(session.next().await.unwrap(), Some(ack(1)));

    let Session { out, mut inbound } = session;
    drop(out);
    let ended = tokio::time::timeout(Duration::from_secs(30), inbound.message())
        .await
        .expect("the core ends the session within 30 s");
    assert_eq!(ended.unwrap(), None);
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

/// J124 records such an update as `input.refused`, which changes no brief.
/// The reply once said `ok: true`, and the runtime took its update as done.
#[tokio::test(flavor = "multi_thread")]
async fn a_brief_update_recorded_as_refused_is_answered_not_ok_with_the_reason() {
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
            value_json: "{not json".into(),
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
                errors: vec!["brief op next_step: key must be a string at line 1 column 2".into()],
                directives: vec![],
            })),
        })
    );
    assert_eq!(session.next().await.unwrap(), Some(ack(1)));
}

const TASK_ADD: &[&str] = &[
    "task",
    "add",
    "--repo",
    REPO,
    "--title",
    "add a health endpoint",
    "--maintenance",
    "--priority",
    "P2",
    "--footprint-files",
    "src/**",
    "--footprint-area",
    "core",
    "--tags",
    "linux",
    "--idem-key",
    "task-1",
];

async fn wait_for_event(h: &Harness, type_name: &str) {
    wait_for_events(h, type_name, 1).await;
}

/// Waits until the log has `n` events of the type.
async fn wait_for_events(h: &Harness, type_name: &str, n: usize) {
    for _ in 0..300 {
        let events = h.events().await;
        let of_the_type = types(&events).into_iter().filter(|name| *name == type_name);
        if of_the_type.count() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no {type_name} within 30 s:\n{}", h.log());
}

fn cmd(cmd_seq: u64, body: Cmd) -> pb::CoreMsg {
    pb::CoreMsg {
        cmd_seq,
        body: Some(body),
    }
}

fn kill(job: &str, reason: &str) -> Cmd {
    Cmd::Kill(pb::Kill {
        job_id: job.into(),
        attempt: 1,
        reason: reason.into(),
        grace_s: 30,
    })
}

fn sorted(mut msgs: Vec<pb::CoreMsg>) -> Vec<pb::CoreMsg> {
    msgs.sort_by_key(|m| format!("{m:?}"));
    msgs
}

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one attempt through three sessions: what each is sent, in order"
)]
async fn each_session_is_sent_what_the_state_owes_its_host_once() {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let first = client
        .register(bearer(register_request(), &token))
        .await
        .unwrap()
        .into_inner();
    h.cli(TASK_ADD).await.unwrap();
    wait_for_event(&h, "token.minted").await;
    // Another host's session is not sent this host's Assign.
    let (mut other, other_token, other_epoch) = other_host_linked(&h, &mut client, "work-2").await;
    other.send(1, Some(heartbeat())).await;
    assert_eq!(other.take(1).await, [ack(1)]);

    // GitHub cannot be read when the session opens: the Assign goes without
    // a token. Its base is the integration branch by name, which the daemon
    // resolves, so it needs no read (J127).
    let github = std::fs::read(h.fake.path()).unwrap();
    std::fs::write(h.fake.path(), "not json").unwrap();
    let mut session = open(&mut client, &token, first.session_epoch).await;
    session.send_as("boot-0", 1, Some(heartbeat())).await;
    let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body else {
        panic!("the session opens with the Assign, before it reads anything")
    };
    std::fs::write(h.fake.path(), &github).unwrap();
    // The state changes with each heartbeat; the Assign is not sent again.
    assert_eq!(session.take(1).await, [ack_as("boot-0", 1)]);
    session.send_as("boot-0", 2, Some(heartbeat())).await;
    assert_eq!(session.take(1).await, [ack_as("boot-0", 2)]);
    let worktree = assign.worktree.clone().unwrap();
    assert_eq!(
        (
            assign.attempt,
            assign.token,
            worktree.base_branch.as_str(),
            worktree.repo.as_str()
        ),
        (1, None, "master", REPO)
    );
    let job = assign.job_id.as_str();

    let at = |kind| {
        Some(Body::RuntimeEvent(pb::RuntimeEvent {
            job_id: job.into(),
            attempt: 1,
            job_seq: 0,
            kind: Some(kind),
        }))
    };
    session
        .send(
            1,
            Some(Body::Accept(pb::Accept {
                job_id: job.into(),
                attempt: 1,
            })),
        )
        .await;
    assert_eq!(session.take(1).await, [ack(1)]);
    session
        .send(
            2,
            Some(Body::Started(pb::Started {
                job_id: job.into(),
                attempt: 1,
                pgid: 4242,
                pid: 4242,
                worktree_path: "/work/T-1/a1".into(),
                branch: "task/T-1".into(),
                base_sha: BASE.into(),
            })),
        )
        .await;
    assert_eq!(session.take(1).await, [ack(2)]);
    // A refreshed token for a running attempt.
    session
        .send(
            3,
            Some(Body::TokenRequest(pb::TokenRequest {
                job_id: job.into(),
                attempt: 1,
            })),
        )
        .await;
    let grant = Cmd::TokenGrant(pb::TokenGrant {
        job_id: job.into(),
        attempt: 1,
        token: "fake-token-2".into(),
        expires_at: None,
    });
    assert_eq!(session.take(2).await, sorted(vec![ack(3), cmd(2, grant)]));
    // A usage limit has the core kill the run.
    session
        .send(
            4,
            at(pb::runtime_event::Kind::LimitError(pb::LimitError {
                window: "five_hour".into(),
                reset_at: Some((std::time::SystemTime::now() + Duration::from_secs(3600)).into()),
            })),
        )
        .await;
    assert_eq!(
        session.take(2).await,
        sorted(vec![ack(4), cmd(3, kill(job, "usage-limit"))])
    );
    // Nor, in a new session, this host's Kill or its refreshed token.
    let mut other = open(&mut client, &other_token, other_epoch).await;
    other.send(2, Some(heartbeat())).await;
    assert_eq!(other.take(1).await, [ack(2)]);
    // An Accept for an attempt this host does not hold is answered Kill.
    session
        .send(
            5,
            Some(Body::Accept(pb::Accept {
                job_id: "J-9".into(),
                attempt: 1,
            })),
        )
        .await;
    assert_eq!(
        session.take(2).await,
        sorted(vec![ack(5), cmd(4, kill("J-9", "superseded"))])
    );
    // A chunk of an attachment records nothing and is acked; the Kill and
    // the grant already sent are not sent again.
    session
        .send(
            6,
            Some(Body::Attachment(pb::Attachment {
                job_id: job.into(),
                attempt: 1,
                last: false,
                ..pb::Attachment::default()
            })),
        )
        .await;
    assert_eq!(session.take(1).await, [ack(6)]);

    // A second link under the same epoch is a new session: it is sent both
    // Kills still owed, and the refreshed token, which has no secret while
    // GitHub cannot be read, is not sent.
    std::fs::write(h.fake.path(), "not json").unwrap();
    let mut session = open(&mut client, &token, first.session_epoch).await;
    session.send(7, Some(heartbeat())).await;
    assert_eq!(
        session.take(3).await,
        sorted(vec![
            ack(7),
            cmd(1, kill(job, "usage-limit")),
            cmd(2, kill("J-9", "superseded"))
        ])
    );
    std::fs::write(h.fake.path(), &github).unwrap();

    // The daemon reports the run finished at seq 7, which the core has
    // committed without its terminal message: the claim is settled.
    let finished = pb::RegisterRequest {
        spool: vec![pb::SpoolCursor {
            boot_id: BOOT.into(),
            last_seq: 7,
        }],
        finished: vec![pb::FinishedAttempt {
            job_id: job.into(),
            attempt: 1,
            boot_id: BOOT.into(),
            seq: 7,
        }],
        ..register_request()
    };
    client
        .register(bearer(finished, &token))
        .await
        .unwrap()
        .into_inner();
    let acked: Vec<fc_domain::payload::HostSpoolAcked> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            if let fc_domain::EventBody::HostSpoolAcked(a) = e.body {
                Some(a)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        acked,
        [fc_domain::payload::HostSpoolAcked {
            host_id: HOST.into(),
            boot_id: BOOT.into(),
            seq: 7,
        }]
    );
}

fn stray_accept() -> Body {
    Body::Accept(pb::Accept {
        job_id: "J-9".into(),
        attempt: 1,
    })
}

/// The `Kill` of a stray was sent only from the broadcast of the recorded
/// decision. A core that died between the commit and the send never sent it,
/// and the next session found nothing owed (F5-J47).
#[tokio::test(flavor = "multi_thread")]
async fn the_kill_of_a_stray_outlives_the_core_and_ends_with_the_ack_of_the_daemon() {
    let (mut h, token) = enrolled(&[]).await;
    let mut before = client(&h).await;
    let (_, session) = link(&mut before, &token, register_request()).await;
    session.send(1, Some(stray_accept())).await;
    let since = std::time::Instant::now();
    let accepted =
        |body: &fc_domain::EventBody| matches!(body, fc_domain::EventBody::AttemptAccepted(_));
    while count(&h.events().await, accepted) == 0 {
        assert!(since.elapsed() < HANG, "no accept:\n{}", h.log());
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    h.stop().await;
    h.start(None).await;

    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let first = session.take(1).await;
    // The stream ends before the daemon applied it: the next one has it too.
    let (reply, mut session) = link(&mut client, &token, register_request()).await;
    let again = session.take(1).await;
    // One order is sent once a session.
    session.send(2, Some(heartbeat())).await;
    let after_heartbeat = session.take(1).await;
    let cmd_ack = |cmd_seq| Some(Body::CmdAck(pb::CmdAck { cmd_seq }));
    session.send(3, cmd_ack(1)).await;
    let after_ack = session.take(1).await;
    // The daemon reports the stray once more: it is owed another Kill.
    session.send(4, Some(stray_accept())).await;
    let reported_again = session.take(2).await;
    session.send(5, cmd_ack(2)).await;
    assert_eq!(session.take(1).await, [ack(5)]);
    let mut last = open(&mut client, &token, reply.session_epoch).await;
    last.send(6, Some(heartbeat())).await;

    let killed = kill("J-9", "superseded");
    assert_eq!(first, [cmd(1, killed.clone())]);
    assert_eq!(again, first);
    assert_eq!(after_heartbeat, [ack(2)]);
    assert_eq!(after_ack, [ack(3)]);
    assert_eq!(reported_again, sorted(vec![ack(4), cmd(2, killed)]));
    assert_eq!(last.take(1).await, [ack(6)]);
    let answered: Vec<Option<String>> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            if let fc_domain::EventBody::HostCmdAcked(acked) = e.body {
                Some(acked.kill_of.map(|at| at.to_string()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(answered, vec![Some("J-9/1".to_owned()); 2]);
}

fn attested(repo: &str) -> pb::BranchAttestation {
    pb::BranchAttestation {
        repo: repo.into(),
        branch: "task/T-1".into(),
        remote_head_sha: "1111111111111111111111111111111111111111".into(),
        read_at: None,
        absent: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attested_remote_is_recorded_as_the_repo_it_serves() {
    // The login changed after the run had begun.
    let [remote, now] =
        ["hunter2", "hunter3"].map(|p| format!("https://bot:{p}@git.example/factory-core.git"));
    let remote = remote.as_str();
    let (h, token) = enrolled_with(&format!("[remotes]\n\"{REPO}\" = \"{now}\"\n"), &[]).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;

    let result = |job: &str, repo: &str| {
        Some(Body::Result(pb::Result {
            job_id: job.into(),
            attempt: 1,
            payload_json: b"{}".to_vec(),
            branch: Some(attested(repo)),
            ..pb::Result::default()
        }))
    };
    session.send(1, result("J-71", remote)).await;
    let other = "https://bot:hunter2@git.example/other.git";
    session.send(2, result("J-72", other)).await;
    session
        .send(
            3,
            Some(Body::Death(pb::Death {
                job_id: "J-73".into(),
                attempt: 1,
                cause: pb::Cause::RuntimeDropped as i32,
                wip_push: Some(attested(remote)),
                ..pb::Death::default()
            })),
        )
        .await;
    assert_eq!(session.take(3).await, sorted(vec![ack(1), ack(2), ack(3)]));

    let repos: Vec<(String, String)> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            if let fc_domain::EventBody::ResultReceived(r) = e.body {
                Some((r.at.to_string(), r.branch_attestation?.repo.0))
            } else if let fc_domain::EventBody::DeathReported(d) = e.body {
                Some((d.at.to_string(), d.wip_push?.repo.0))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        repos,
        [
            ("J-71/1".to_owned(), REPO.to_owned()),
            (
                "J-72/1".to_owned(),
                "https://git.example/other.git".to_owned()
            ),
            ("J-73/1".to_owned(), REPO.to_owned()),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_owed_is_sent_once_to_its_host_and_to_no_other() {
    let (h, token) = enrolled(&[]).await;
    // No merge, and so no cleanup, before the host is gone.
    h.ci_after(u32::MAX);
    let daemon =
        daemon::StubDaemon::spawn(h.endpoint(), h.ca(), HOST, &token, h.fake.path().into());
    h.cli(TASK_ADD).await.unwrap();
    wait_for_event(&h, "result.received").await;
    // The host that ran the task goes away, so its cleanup stays owed.
    drop(daemon);
    h.ci_after(0);
    wait_for_event(&h, "cleanup.requested").await;
    assert!(
        !types(&h.events().await).contains(&"cleanup.done"),
        "the cleanup is still owed"
    );

    let mut client = client(&h).await;
    let mut other = other_host(&h, &mut client, "work-2").await;
    other.send(1, Some(heartbeat())).await;
    assert_eq!(other.take(1).await, [ack(1)]);

    // The host's next session opens with the cleanup, and sends it once.
    let worktrees: Vec<String> = h
        .events()
        .await
        .into_iter()
        .filter_map(|e| {
            if let fc_domain::EventBody::AttemptStarted(s) = e.body {
                Some(s.worktree_path)
            } else {
                None
            }
        })
        .collect();
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    session.send(1, Some(heartbeat())).await;
    let first = session.next().await.unwrap().unwrap();
    assert_eq!(
        first.body,
        Some(Cmd::Cleanup(pb::Cleanup {
            task_id: "T-1".into(),
            paths: worktrees,
        }))
    );
    assert_eq!(session.take(1).await, [ack(1)]);
    session.send(2, Some(heartbeat())).await;
    assert_eq!(session.take(1).await, [ack(2)]);
}

/// The worker is told why it runs again. The test runtime's prompt is the task
/// text alone, so the host offers `claude-cli`.
#[tokio::test(flavor = "multi_thread")]
async fn the_assign_after_an_unstick_holds_its_reason_in_the_prompt() {
    let claude = "[[tiers.standard]]\nruntime = \"claude-cli\"\nmodel = \"sonnet\"\n";
    let (h, token) = enrolled_with(claude, &[]).await;
    let mut request = register_request();
    request.runtimes[0].runtime = "claude-cli".into();
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, request).await;
    h.cli(TASK_ADD).await.unwrap();

    let mut prompts = Vec::new();
    for run in 0..4 {
        if run == 3 {
            // T-1 is at its cap.
            wait_for_event(&h, "job.finished").await;
            h.unstick("T-1", "split this").await;
        }
        let assign = loop {
            let msg = session.next().await.unwrap().unwrap();
            if let Some(Cmd::Assign(assign)) = msg.body {
                break assign;
            }
        };
        let (job_id, attempt) = (assign.job_id, assign.attempt);
        prompts.push(assign.rendered_prompt);
        let accept = pb::Accept {
            job_id: job_id.clone(),
            attempt,
        };
        let death = pb::Death {
            job_id,
            attempt,
            cause: pb::Cause::BudgetExceeded as i32,
            ..pb::Death::default()
        };
        session.send(2 * run + 1, Some(Body::Accept(accept))).await;
        session.send(2 * run + 2, Some(Body::Death(death))).await;
    }

    let unstuck: Vec<bool> = prompts
        .iter()
        .map(|prompt| prompt.ends_with("\n\n## Unstick\n\nsplit this\n"))
        .collect();
    assert_eq!(unstuck, [false, false, false, true], "{prompts:?}");
}

/// A review of PR 7 at `BASE`, which no rule asks for.
fn review_created() -> fc_domain::EventBody {
    let subject = ReviewSubject {
        repo: REPO.into(),
        pr: 7,
        head_sha: BASE.into(),
    };
    fc_domain::EventBody::JobCreated(JobCreated {
        job_id: JobId(900),
        work: Work::Taskless(Taskless {
            work: TasklessWork::Review { subject },
            priority: None,
        }),
        tier: Tier::Complex,
        limits: knobs::READER_LIMITS,
        schema: knobs::REVIEW_SCHEMA.into(),
    })
}

/// The result of a review that passed.
fn review_passed(job: &str) -> Body {
    let payload = serde_json::json!({
        "schema": "review/1", "kind": "review",
        "payload": {"verdict": "pass", "summary": "nothing to change"},
        "brief_final": {"finished": "reviewed the head", "done": [], "verified": [],
            "decisions": [], "dead_ends": [], "next_step": "none"},
    });
    Body::Result(pb::Result {
        job_id: job.into(),
        attempt: 1,
        payload_json: serde_json::to_vec(&payload).unwrap(),
        ..pb::Result::default()
    })
}

/// A daemon from before the cleanup of jobs looks for a git repository above
/// the attempt's directory, finds none, and says so (F6-J38). Its answer
/// raises one alert, and the daemon that follows it is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_cannot_clean_a_job_is_asked_once_and_the_next_one_again() {
    let (mut h, token) = enrolled_with(COMPLEX, &[]).await;
    h.stop().await;
    h.db.append(&[review_created()]).await;
    h.start(None).await;
    let mut first = client(&h).await;
    let (_, mut session) = link(&mut first, &token, register_request()).await;
    let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body else {
        panic!("the session opens with the Assign")
    };
    let job = assign.job_id;
    let accept = pb::Accept {
        job_id: job.clone(),
        attempt: 1,
    };
    let started = pb::Started {
        job_id: job.clone(),
        attempt: 1,
        pgid: 4242,
        pid: 4242,
        worktree_path: format!("/work/{job}/a1"),
        base_sha: BASE.into(),
        ..pb::Started::default()
    };
    session.send(1, Some(Body::Accept(accept))).await;
    session.send(2, Some(Body::Started(started))).await;
    assert_eq!(session.take(2).await, sorted(vec![ack(1), ack(2)]));
    session.send(3, Some(review_passed(&job))).await;
    let cleanup = |cmd_seq| {
        let body = pb::Cleanup {
            task_id: job.clone(),
            paths: vec![],
        };
        cmd(cmd_seq, Cmd::Cleanup(body))
    };
    assert_eq!(session.take(2).await, sorted(vec![ack(3), cleanup(2)]));

    // The core dies before the answer, and asks again in the next session.
    h.stop().await;
    h.start(None).await;
    let mut second = client(&h).await;
    let (_, mut session) = link(&mut second, &token, register_request()).await;
    assert_eq!(session.take(1).await, [cleanup(1)]);
    let answer = |kept: Vec<pb::KeptPath>| {
        Some(Body::CleanupDone(pb::CleanupDone {
            task_id: job.clone(),
            removed: vec![],
            kept,
        }))
    };
    let unreadable = pb::KeptPath {
        path: format!("/work/{job}/a1"),
        reason: "unreadable: not a git repository".into(),
    };
    session.send(4, answer(vec![unreadable])).await;
    session.send(5, Some(heartbeat())).await;
    assert_eq!(session.take(2).await, sorted(vec![ack(4), ack(5)]));

    // The same daemon in a new session is not asked again.
    let (_, mut session) = link(&mut second, &token, register_request()).await;
    session.send(6, Some(heartbeat())).await;
    assert_eq!(session.take(1).await, [ack(6)]);

    let upgraded = pb::RegisterRequest {
        boot_id: "boot-2".into(),
        ..register_request()
    };
    let (_, mut session) = link(&mut second, &token, upgraded).await;
    assert_eq!(session.take(1).await, [cleanup(1)]);
    session.send_as("boot-2", 1, answer(vec![])).await;
    assert_eq!(session.take(1).await, [ack_as("boot-2", 1)]);

    let about: Vec<&str> = types(&h.events().await)
        .into_iter()
        .filter(|name| name.starts_with("cleanup.") || name.starts_with("alert."))
        .collect();
    assert_eq!(
        about,
        [
            "cleanup.requested",
            "cleanup.done",
            "alert.raised",
            "cleanup.requested",
            "cleanup.done",
            "alert.cleared",
        ]
    );
}

/// The ack of a stray's `Kill` settles it, and that of an attempt's does not:
/// only the end of the run does. Both can have the reason `superseded`.
#[tokio::test(flavor = "multi_thread")]
async fn a_redraft_sends_the_kill_of_the_older_drafter_once() {
    let (mut h, token) = enrolled_with(COMPLEX, &[]).await;
    h.stop().await;
    h.db.append(&[decisions::raised("D-1")]).await;
    h.start(None).await;
    let mut client = client(&h).await;
    let (_, mut session) = link(&mut client, &token, register_request()).await;
    let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body else {
        panic!("the session opens with the Assign of the drafter")
    };
    let job = assign.job_id;
    let accept = pb::Accept {
        job_id: job.clone(),
        attempt: 1,
    };
    let started = pb::Started {
        job_id: job.clone(),
        attempt: 1,
        pgid: 4242,
        pid: 4242,
        worktree_path: format!("/work/{job}/a1"),
        base_sha: BASE.into(),
        ..pb::Started::default()
    };
    session.send(1, Some(Body::Accept(accept.clone()))).await;
    session.send(2, Some(Body::Started(started))).await;
    assert_eq!(session.take(2).await, sorted(vec![ack(1), ack(2)]));

    // The Kill of another run, a stray, is owed all the time.
    session.send(3, Some(stray_accept())).await;
    let other = cmd(2, kill("J-9", "superseded"));
    assert_eq!(session.take(2).await, sorted(vec![ack(3), other]));

    // No draft is in yet, so only the user can order another one.
    let line = ["decision", "redraft", "D-1"];
    assert!(h.cli(&line).await.unwrap_err().contains("has no draft yet"));
    let ordered = h.cli_with("user.token", &line).await.unwrap();

    assert!(
        ordered.starts_with("ordered draft 2 of D-1 as event "),
        "{ordered}"
    );
    let killed = cmd(3, kill(&job, "superseded"));
    assert_eq!(session.take(1).await, [killed]);
    let cmd_ack = |cmd_seq| Some(Body::CmdAck(pb::CmdAck { cmd_seq }));
    session.send(4, cmd_ack(3)).await;
    session.send(5, Some(heartbeat())).await;
    session.send(6, Some(heartbeat())).await;
    assert_eq!(session.take(3).await, [ack(4), ack(5), ack(6)]);

    // The end of the run settles that Kill. A daemon that still reports the run
    // is owed the Kill of a stray.
    let death = pb::Death {
        job_id: job.clone(),
        attempt: 1,
        cause: pb::Cause::Cancelled as i32,
        ..pb::Death::default()
    };
    session.send(7, Some(Body::Death(death))).await;
    let cleanup = pb::Cleanup {
        task_id: job.clone(),
        paths: vec![],
    };
    let after_death = sorted(vec![ack(7), cmd(4, Cmd::Cleanup(cleanup))]);
    assert_eq!(session.take(2).await, after_death);
    session.send(8, Some(Body::Accept(accept))).await;
    let stray = cmd(5, kill(&job, "superseded"));
    assert_eq!(session.take(2).await, sorted(vec![ack(8), stray]));
}

/// A run of `TASK_ADD` on `HOST`, killed for a usage limit. The daemon acks
/// the `Kill`, reports no `Death` and goes on with its heartbeats. Returns
/// the session too, which stays open.
async fn a_kill_taken_and_never_answered() -> (Harness, Session) {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let registered = client
        .register(bearer(register_request(), &token))
        .await
        .unwrap()
        .into_inner();
    h.cli(TASK_ADD).await.unwrap();
    wait_for_event(&h, "token.minted").await;
    let mut session = open(&mut client, &token, registered.session_epoch).await;
    let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body else {
        panic!("the session opens with the Assign")
    };
    let job = assign.job_id.as_str();
    let accept = Body::Accept(pb::Accept {
        job_id: job.into(),
        attempt: 1,
    });
    let started = Body::Started(pb::Started {
        job_id: job.into(),
        attempt: 1,
        pgid: 4242,
        pid: 4242,
        worktree_path: "/work/T-1/a1".into(),
        branch: "task/T-1".into(),
        base_sha: BASE.into(),
    });
    let limit = Body::RuntimeEvent(pb::RuntimeEvent {
        job_id: job.into(),
        attempt: 1,
        job_seq: 0,
        kind: Some(pb::runtime_event::Kind::LimitError(pb::LimitError {
            window: "five_hour".into(),
            reset_at: Some((std::time::SystemTime::now() + Duration::from_secs(3600)).into()),
        })),
    });
    session.send(1, Some(accept)).await;
    assert_eq!(session.take(1).await, [ack(1)]);
    session.send(2, Some(started)).await;
    assert_eq!(session.take(1).await, [ack(2)]);
    session.send(3, Some(limit)).await;
    assert_eq!(
        session.take(2).await,
        sorted(vec![ack(3), cmd(2, kill(job, "usage-limit"))])
    );
    let applied = Body::CmdAck(pb::CmdAck { cmd_seq: 2 });
    session.send(4, Some(applied)).await;
    assert_eq!(session.take(1).await, [ack(4)]);
    // The Kill is not sent a second time in the session.
    for seq in 5..8 {
        session.send(seq, Some(heartbeat())).await;
        assert_eq!(session.take(1).await, [ack(seq)]);
    }
    (h, session)
}

/// Issue 64: the daemon takes the `Kill`, acks it and never reports a
/// `Death`. The core sends the `Kill` once and keeps the run.
///
/// The core reads the system's clock and has none for tests, so the five
/// minutes of the deadline do not pass in this process. The test folds the
/// log that the core recorded and lets the clock of the rules pass over it,
/// with the heartbeats of the host (F5-J55).
#[tokio::test(flavor = "multi_thread")]
async fn a_kill_that_the_daemon_takes_and_never_answers_ends_the_run_at_the_deadline() {
    use fc_domain::model::{Alert, AlertKind, AttestedBy, Cause, HostLoad, KillReason, Subject};
    use fc_domain::payload::{DeathClassified, HostHeartbeat, TickClock, TickTrigger};
    use fc_domain::state::AttemptState;
    use fc_domain::{AttemptRef, EventBody, HostId, Intent, Span, State, knobs, step};

    let (h, _session) = a_kill_taken_and_never_answered().await;
    let mut state: State = fc_domain::replay::fold(&h.events().await);
    let host: HostId = HOST.into();
    let (job, attempt) = state.live_attempts().next().expect("the run is still live");
    let at = AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    };
    let order = attempt.kill_ordered.clone().expect("the kill is on record");
    let reserved = state.reserved_on(&host);
    let owed_kill = Intent::Kill {
        at,
        host_id: host.clone(),
        reason: KillReason::UsageLimit,
    };
    assert_eq!(
        (attempt.state.clone(), order.reason, state.alerts.clone()),
        (AttemptState::Running, KillReason::UsageLimit, vec![])
    );
    assert!(state.outbox().contains(&owed_kill));
    let runtimes = state.hosts[&host]
        .registration
        .as_ref()
        .expect("the host registered")
        .runtimes
        .clone();
    let pass_at = |state: &mut State, now| {
        let tick = EventBody::TickClock(TickClock {
            tick_no: state.tick_no + 1,
            now,
            trigger: TickTrigger::Periodic,
        });
        let beat = EventBody::HostHeartbeat(HostHeartbeat {
            host_id: host.clone(),
            load: HostLoad::default(),
            runtimes: runtimes.clone(),
        });
        let mut decisions = step(state, &tick).expect("the tick settles");
        decisions.extend(step(state, &beat).expect("the heartbeat settles"));
        decisions
    };
    let deadline = order.at + knobs::KILL_DEADLINE;
    let mut before = Vec::new();
    while state.now + Span::secs(20) < deadline {
        let now = state.now + Span::secs(20);
        before.extend(pass_at(&mut state, now));
    }
    let at_the_deadline = pass_at(&mut state, deadline);

    assert_eq!(before, vec![]);
    assert_eq!(
        at_the_deadline.first(),
        Some(&EventBody::DeathClassified(DeathClassified {
            at,
            cause: Cause::Usage,
            attested_by: AttestedBy::Runtime,
            counted: false,
            next_attempt_at: None,
        }))
    );
    let alert = Alert {
        kind: AlertKind::KillUnanswered,
        subject: Subject::Host {
            host_id: host.clone(),
        },
        detail: format!(
            "{at}: no end reported 300 s after its kill (usage-limit); the run may still \
             live, and its reservation is kept"
        ),
    };
    assert_eq!(state.alerts, [alert]);
    assert_eq!(state.reserved_on(&host), reserved);
    assert!(!state.outbox().contains(&owed_kill));
}

/// Flow 5 §8.2: a run of `TASK_ADD` on `HOST` that is at its turn budget. The
/// session has read everything up to the ack of the last turn, and `seq` is
/// the next one of the daemon.
async fn at_its_turn_budget() -> (Harness, Session, String, u64) {
    let (h, token) = enrolled(&[]).await;
    let mut client = client(&h).await;
    let registered = client
        .register(bearer(register_request(), &token))
        .await
        .unwrap()
        .into_inner();
    h.cli(TASK_ADD).await.unwrap();
    wait_for_event(&h, "token.minted").await;
    let mut session = open(&mut client, &token, registered.session_epoch).await;
    let Some(Cmd::Assign(assign)) = session.next().await.unwrap().unwrap().body else {
        panic!("the session opens with the Assign")
    };
    let job = assign.job_id;
    let accept = Body::Accept(pb::Accept {
        job_id: job.clone(),
        attempt: 1,
    });
    let started = Body::Started(pb::Started {
        job_id: job.clone(),
        attempt: 1,
        pgid: 4242,
        pid: 4242,
        worktree_path: "/work/T-1/a1".into(),
        branch: "task/T-1".into(),
        base_sha: BASE.into(),
    });
    session.send(1, Some(accept)).await;
    session.send(2, Some(started)).await;
    for turn in 1..=74 {
        session.send(turn + 2, Some(a_turn(&job))).await;
    }
    let acks: Vec<pb::CoreMsg> = (1..=76).map(ack).collect();
    assert_eq!(session.take(76).await, sorted(acks));
    (h, session, job, 77)
}

fn a_turn(job: &str) -> Body {
    Body::RuntimeEvent(pb::RuntimeEvent {
        job_id: job.into(),
        attempt: 1,
        job_seq: 0,
        kind: Some(pb::runtime_event::Kind::Turn(pb::Turn {
            context_tokens: 1_000,
            ..pb::Turn::default()
        })),
    })
}

fn checkpoint_directive(job: &str) -> Cmd {
    Cmd::Directive(pb::Directive {
        job_id: job.into(),
        attempt: 1,
        kind: pb::directive::Kind::Checkpoint as i32,
        text: fc_core::convert::CHECKPOINT.into(),
    })
}

/// The run's `brief_update`, and the core's answer to it before the ack.
async fn directives_of_a_brief_update(session: &mut Session, job: &str, seq: u64) -> Vec<String> {
    let update = pb::BriefUpdate {
        job_id: job.into(),
        attempt: 1,
        request_id: format!("req-{seq}"),
        ops: vec![pb::BriefOp {
            op: pb::brief_op::Op::Set as i32,
            field: "next_step".into(),
            value_json: r#""run the tests""#.into(),
        }],
    };
    session.send(seq, Some(Body::BriefUpdate(update))).await;
    let Some(Cmd::BriefReply(reply)) = session.next().await.unwrap().unwrap().body else {
        panic!("a brief update is answered before its ack")
    };
    assert_eq!(session.take(1).await, [ack(seq)]);
    assert!(reply.ok, "{reply:?}");
    reply.directives
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_at_its_budget_is_sent_the_checkpoint_directive_until_it_is_delivered() {
    let (h, mut session, job, seq) = at_its_turn_budget().await;
    assert_eq!(
        directives_of_a_brief_update(&mut session, &job, seq).await,
        Vec::<String>::new()
    );

    session.send(seq + 1, Some(a_turn(&job))).await;
    assert_eq!(
        session.take(2).await,
        sorted(vec![ack(seq + 1), cmd(2, checkpoint_directive(&job))])
    );
    // Another host's session is not sent this host's directive.
    let mut other = other_host(&h, &mut client(&h).await, "work-2").await;
    other.send(1, Some(heartbeat())).await;
    assert_eq!(other.take(1).await, [ack(1)]);
    // Once for each session, and on every brief update while it is owed.
    session.send(seq + 2, Some(a_turn(&job))).await;
    assert_eq!(session.take(1).await, [ack(seq + 2)]);
    for next in [seq + 3, seq + 4] {
        assert_eq!(
            directives_of_a_brief_update(&mut session, &job, next).await,
            [fc_core::convert::CHECKPOINT]
        );
    }

    let delivered = Body::RuntimeEvent(pb::RuntimeEvent {
        job_id: job.clone(),
        attempt: 1,
        job_seq: 0,
        kind: Some(pb::runtime_event::Kind::DirectiveDelivered(
            pb::DirectiveDelivered {
                channel: "stdin".into(),
            },
        )),
    });
    session.send(seq + 5, Some(delivered)).await;
    assert_eq!(session.take(1).await, [ack(seq + 5)]);
    assert_eq!(
        directives_of_a_brief_update(&mut session, &job, seq + 6).await,
        Vec::<String>::new()
    );
    let issued = types(&h.events().await)
        .iter()
        .filter(|name| **name == "directive.issued")
        .count();
    assert_eq!(issued, 1);
}

/// Values that a faulty daemon could send, from a fixed seed (xorshift64).
struct Hostile {
    seed: u64,
    /// The last job that the core assigned, so that messages reach its rules.
    job: String,
}

impl Hostile {
    fn number(&mut self) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        let len = u64::try_from(from.len()).unwrap();
        let at = usize::try_from(self.number() % len).unwrap();
        from.get(at).expect("a list with values").clone()
    }

    fn int(&mut self) -> u64 {
        let highest = i64::MAX.unsigned_abs();
        self.pick(&[0, 1, 2, 1 << 32, highest, highest + 1, u64::MAX])
    }

    fn small(&mut self) -> u32 {
        self.pick(&[0, 1, 1, 1, 2, u32::MAX])
    }

    fn signed(&mut self) -> i32 {
        self.pick(&[0, 1, 2, 3, 7, 99, -1, i32::MIN, i32::MAX])
    }

    fn float(&mut self) -> f32 {
        self.pick(&[
            0.0,
            -0.0,
            50.0,
            -1.0,
            1e16,
            f32::MAX,
            f32::NAN,
            f32::INFINITY,
        ])
    }

    fn time(&mut self) -> Option<prost_types::Timestamp> {
        let seconds = self.pick(&[0, 1_797_000_000, 9_223_372_036_854_775, i64::MIN, i64::MAX]);
        let nanos = self.pick(&[0, -1, i32::MIN, i32::MAX]);
        self.pick(&[None, Some(prost_types::Timestamp { seconds, nanos })])
    }

    fn text(&mut self) -> String {
        let long = "x".repeat(3_000);
        let texts = [
            "",
            "a",
            "nul \0 here",
            "\u{E000}0",
            "@/etc/passwd",
            "../..",
            &long,
        ];
        self.pick(&texts).to_owned()
    }

    fn job(&mut self) -> String {
        let live = self.job.clone();
        let (none, over) = (String::new(), "J-18446744073709551616".to_owned());
        self.pick(&[live.clone(), live.clone(), live, "J-9".into(), over, none])
    }

    fn json(&mut self) -> String {
        let flat = [
            "",
            "{",
            "1e999",
            "1.7976931348623157e308",
            "[0.1, 5e-324, -1.5e17, 9.223372036854775807e18]",
            "1e16",
            "-0.0",
            "18446744073709551616",
            r#""\ud800""#,
            r#""\u0000""#,
            r#""next""#,
            r#"["a"]"#,
            r#"{"chose":"a","chose":"b","rejected":"","why":""}"#,
            r#"{"outcome":"finish","branch":null}"#,
        ];
        let flat = self.pick(&flat).to_owned();
        let long = format!("\"{}\"", "x".repeat(3_000));
        let levels = self.pick(&[64, 65, 127, 128, 200_000]);
        self.pick(&[flat.clone(), flat, long, nested(levels)])
    }

    fn exit(&mut self) -> Option<pb::Exit> {
        let exit = pb::Exit {
            code: Some(self.signed()),
            signal: Some(self.signed()),
            runtime_subtype: self.text(),
        };
        self.pick(&[None, Some(exit)])
    }

    fn attestation(&mut self) -> Option<pb::BranchAttestation> {
        let branch = pb::BranchAttestation {
            repo: self.text(),
            branch: self.text(),
            remote_head_sha: self.text(),
            read_at: self.time(),
            absent: self.pick(&[true, false]),
        };
        self.pick(&[None, Some(branch)])
    }

    fn runtimes(&mut self) -> Vec<pb::RuntimeInfo> {
        vec![pb::RuntimeInfo {
            runtime: self.pick(&["claude-cli", "claude-cli", "", "nul\0"]).into(),
            version: self.text(),
            available: self.pick(&[true, true, false]),
            slots: self.small(),
            probe_detail: self.text(),
        }]
    }

    fn event_kind(&mut self) -> pb::runtime_event::Kind {
        use pb::runtime_event::Kind;
        match self.number() % 8 {
            0 => Kind::Init(pb::SessionInit {
                session_ref: self.text(),
                model: self.text(),
                tools: vec![self.text()],
            }),
            1 => Kind::Turn(pb::Turn {
                turn_no: self.small(),
                input_tokens: self.int(),
                output_tokens: self.int(),
                cache_read_tokens: self.int(),
                cache_write_tokens: self.int(),
                context_tokens: self.int(),
            }),
            2 => Kind::ToolUse(pb::ToolUse {
                tool: self.text(),
                tool_use_id: self.text(),
            }),
            3 => Kind::LimitError(pb::LimitError {
                window: self.pick(&["five_hour", "seven_day", ""]).into(),
                reset_at: self.time(),
            }),
            4 => Kind::ApiError(pb::ApiError {
                r#type: self.text(),
                status: self.small(),
            }),
            5 => Kind::DirectiveDelivered(pb::DirectiveDelivered {
                channel: self.text(),
            }),
            6 => Kind::ResultResume(pb::ResultResume {
                errors: vec![self.text()],
                context_tokens: self.int(),
            }),
            _ => Kind::ToolResult(pb::ToolResult {
                tool_use_id: self.text(),
            }),
        }
    }

    fn result(&mut self, job_id: String, attempt: u32) -> Body {
        Body::Result(pb::Result {
            job_id,
            attempt,
            payload_json: self.json().into_bytes(),
            exit: self.exit(),
            totals: Some(pb::Totals {
                turns: self.small(),
                input_tokens: self.int(),
                output_tokens: self.int(),
                cache_read_tokens: self.int(),
                cache_write_tokens: self.int(),
                cost_usd_estimate: f64::from(self.float()),
            }),
            branch: self.attestation(),
            result_resumed: true,
            raw_tail_ref: self.text(),
        })
    }

    fn death(&mut self, job_id: String, attempt: u32) -> Body {
        Body::Death(pb::Death {
            job_id,
            attempt,
            cause: self.signed(),
            exit: self.exit(),
            limit_reset_at: self.time(),
            schema_errors_json: self.json(),
            wip_push: self.attestation(),
            raw_tail_ref: self.text(),
        })
    }

    fn body(&mut self) -> Option<Body> {
        let (job_id, attempt) = (self.job(), self.small());
        Some(match self.number() % 16 {
            0 => return None,
            1 => Body::Accept(pb::Accept { job_id, attempt }),
            2 => Body::Reject(pb::Reject {
                job_id,
                attempt,
                reason: self.signed(),
                detail: self.text(),
            }),
            3 => Body::Started(pb::Started {
                job_id,
                attempt,
                pgid: self.signed(),
                pid: self.signed(),
                worktree_path: self.text(),
                branch: self.text(),
                base_sha: self.text(),
            }),
            4 => Body::RuntimeEvent(pb::RuntimeEvent {
                job_id,
                attempt,
                job_seq: self.int(),
                kind: Some(self.event_kind()),
            }),
            5 => Body::ResourceSample(pb::ResourceSample {
                job_id,
                attempt,
                cores: self.float(),
                rss_gb: self.float(),
                disk_gb: self.float(),
            }),
            6 => Body::BriefUpdate(pb::BriefUpdate {
                job_id,
                attempt,
                request_id: self.text(),
                ops: vec![pb::BriefOp {
                    op: self.signed(),
                    field: self
                        .pick(&["next_step", "done", "decisions", "state.notes", ""])
                        .into(),
                    value_json: self.json(),
                }],
            }),
            7 => self.result(job_id, attempt),
            8 => self.death(job_id, attempt),
            9 => Body::Heartbeat(pb::Heartbeat {
                load: Some(pb::HostLoad {
                    cores_used: self.float(),
                    ram_used_mb: self.int(),
                    disk_gb_free: self.int(),
                }),
                runtimes: self.runtimes(),
            }),
            10 => Body::UsageSample(pb::UsageSample {
                pool: self.pick(&["pool-a", ""]).into(),
                five_h_pct: self.float(),
                seven_d_pct: self.float(),
                five_h_resets_at: self.time(),
                seven_d_resets_at: self.time(),
                sampled_at: self.time(),
                source: self.signed(),
                job_id,
                attempt,
            }),
            11 => Body::UsageProbe(pb::UsageProbe {
                pool: self.pick(&["pool-a", ""]).into(),
                state: self.signed(),
                detail: self.text(),
            }),
            12 => Body::TokenRequest(pb::TokenRequest { job_id, attempt }),
            13 => Body::Attachment(pb::Attachment {
                id: self.text(),
                job_id,
                attempt,
                kind: self.text(),
                chunk: self.small(),
                last: self.pick(&[true, false]),
                data: self.text().into_bytes(),
            }),
            14 => Body::CleanupDone(pb::CleanupDone {
                task_id: self.pick(&["T-1", "T-18446744073709551615", ""]).into(),
                removed: vec![self.text()],
                kept: vec![pb::KeptPath {
                    path: self.text(),
                    reason: self.text(),
                }],
            }),
            _ => Body::CmdAck(pb::CmdAck {
                cmd_seq: self.int(),
            }),
        })
    }

    fn registration(&mut self) -> pb::RegisterRequest {
        let (job_id, attempt) = (self.job(), self.small());
        let last_seq = self.int();
        pb::RegisterRequest {
            daemon_version: self.text(),
            tags: vec!["linux".into(), self.text()],
            resources: Some(pb::Resources {
                cores: self.small(),
                ram_mb: self.int(),
                disk_gb_free: self.int(),
                disk_gb_total: self.int(),
            }),
            properties: Some(pb::HostProperties {
                load_ceiling_pct: Some(self.small()),
                max_jobs: Some(self.small()),
            }),
            runtimes: self.runtimes(),
            running: vec![pb::RunningAttempt {
                job_id: job_id.clone(),
                attempt,
                pgid: self.signed(),
                started_at: self.time(),
            }],
            spool: vec![pb::SpoolCursor {
                boot_id: BOOT.into(),
                last_seq,
            }],
            last_cmd_seq_applied: self.int(),
            finished: vec![pb::FinishedAttempt {
                job_id,
                attempt,
                boot_id: BOOT.into(),
                seq: last_seq,
            }],
            ..register_request()
        }
    }
}

/// The principle of F5-J90: whatever an enrolled daemon sends, each message
/// ends in an ack, each `Register` in an answer, and the core lives and
/// starts again on the log that this leaves.
#[tokio::test(flavor = "multi_thread")]
async fn whatever_a_daemon_sends_is_acked_and_the_core_lives() {
    let claude = "[[tiers.standard]]\nruntime = \"claude-cli\"\nmodel = \"sonnet\"\n";
    let (mut h, token) = enrolled_with(claude, &["--usage-probe", "pool-a"]).await;
    let mut client = client(&h).await;
    let mut request = register_request();
    request.runtimes[0].runtime = "claude-cli".into();
    h.cli(TASK_ADD).await.unwrap();
    let mut hostile = Hostile {
        seed: 0x5EED,
        job: String::new(),
    };
    let mut seq = 0;

    for _ in 0..4 {
        let answer = client
            .register(bearer(hostile.registration(), &token))
            .await;
        if let Err(status) = answer {
            assert_eq!(status.code(), Code::InvalidArgument, "{status}");
        }
        let (_, mut session) = link(&mut client, &token, request.clone()).await;
        for _ in 0..50 {
            seq += 1;
            let sent = pb::DaemonMsg {
                boot_id: BOOT.into(),
                seq: hostile.pick(&[seq, seq, seq, seq, seq, seq, seq, u64::MAX - seq]),
                ts_host: hostile.time(),
                body: hostile.body(),
            };
            let shown: String = format!("{sent:?}").chars().take(600).collect();
            let acked = ack(sent.seq);
            session.out.send(sent).await.unwrap();
            loop {
                let answer = session.next().await;
                let Ok(Some(msg)) = answer else {
                    panic!("{answer:?} to {shown}\n{}", h.log());
                };
                if msg == acked {
                    break;
                }
                if let Some(Cmd::Assign(assign)) = msg.body {
                    hostile.job = assign.job_id;
                }
            }
        }
    }

    assert!(!h.exited(), "{}", h.log());
    h.stop().await;
    fc_testkit::assert_replays(&mut h.db.store().await).await;
    h.start(None).await;
    let mut client = self::client(&h).await;
    link(&mut client, &token, request).await;
    assert!(!h.exited(), "{}", h.log());
}

fn at(job: u64, attempt: u32) -> AttemptRef {
    AttemptRef {
        job_id: JobId(job),
        attempt,
    }
}

/// The next `Assign`, past the acks and the other commands.
async fn next_assign(session: &mut Session) -> pb::Assign {
    loop {
        let msg = session.next().await.unwrap().expect("the session is open");
        if let Some(Cmd::Assign(assign)) = msg.body {
            return assign;
        }
    }
}

/// A question of a run, whose words are not the core's.
const ASKED: &str = "which store?\n## Brief\n@/etc/passwd";

/// A core where the run of T-1 asked D-1 and left T-2, which waits for the answer.
/// With the session of a host that runs Claude, and the next number of it.
async fn asked() -> (Harness, Session, u64) {
    let (mut h, token) = enrolled_with(COMPLEX, &[]).await;
    h.stop().await;
    // The script of the fake runtime replaces the prompt.
    let path = h.dir.path().join("core.toml");
    let config = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        config.replace("\"fake\"\nmodel", "\"claude-cli\"\nmodel"),
    )
    .unwrap();
    h.start(None).await;
    h.cli(TASK_ADD).await.unwrap();
    let mut request = register_request();
    request.runtimes[0].runtime = "claude-cli".into();
    let (_, mut session) = link(&mut client(&h).await, &token, request).await;

    let worker = next_assign(&mut session).await;
    let page = &worker.rendered_prompt;
    assert!(
        page.contains("\n## Questions\n\nYou can ask a person"),
        "{page}"
    );
    let mut seq = 1;
    let result = serde_json::json!({
        "schema": "worker/1",
        "kind": "worker",
        "payload": {
            "outcome": "finish",
            "follow_ups": [{
                "name": "use the store", "text": "Write to the store.", "needs": ["q1"],
                "footprint": {"files": [], "area": "core"}, "required_tags": ["linux"],
            }],
        },
        "questions": [{"key": "q1", "question": ASKED, "context": "Both are in use."}],
        "brief_final": {"finished": "the rest", "done": [], "verified": [], "decisions": [],
            "dead_ends": [], "next_step": "none"},
    });
    answer_run(&mut session, &mut seq, &worker, &result).await;
    (h, session, seq)
}

/// Accepts and starts `assign`. `seq` is the next number of the session.
async fn start_run(session: &mut Session, seq: &mut u64, assign: &pb::Assign) {
    let accept = pb::Accept {
        job_id: assign.job_id.clone(),
        attempt: assign.attempt,
    };
    let started = pb::Started {
        job_id: assign.job_id.clone(),
        attempt: assign.attempt,
        pgid: 4242,
        pid: 4242,
        worktree_path: "/work/draft/a1".into(),
        base_sha: BASE.into(),
        ..pb::Started::default()
    };
    for body in [Body::Accept(accept), Body::Started(started)] {
        session.send(*seq, Some(body)).await;
        *seq += 1;
    }
}

/// Runs `assign` to its end, with `answer` as its result.
async fn answer_run(
    session: &mut Session,
    seq: &mut u64,
    assign: &pb::Assign,
    answer: &serde_json::Value,
) {
    start_run(session, seq, assign).await;
    let result = pb::Result {
        job_id: assign.job_id.clone(),
        attempt: assign.attempt,
        payload_json: serde_json::to_vec(answer).unwrap(),
        ..pb::Result::default()
    };
    session.send(*seq, Some(Body::Result(result))).await;
    *seq += 1;
}

/// What a drafter answers that recommends an A of this grade, with two rows.
fn draft_of(grade: &str) -> serde_json::Value {
    let rows = [
        decisions::row_of("r1", &[]),
        decisions::row_of("r2", &["r1"]),
    ];
    let entry = decisions::entry_of(&[
        decisions::full_option("A", grade, &rows),
        decisions::full_option("B", "easy", &[]),
    ]);
    decisions::drafter_answer(&serde_json::json!({"entry": entry}))
}

/// The events about decisions and judgments, and the tasks that were made.
async fn decided(h: &Harness) -> Vec<String> {
    let events = h.events().await;
    let mut made = types(&events);
    made.retain(|name| {
        let (of, _) = name.split_once('.').expect("a type has a dot");
        ["decision", "judgment"].contains(&of) || *name == "task.created"
    });
    made.into_iter().map(str::to_owned).collect()
}

/// Flow 2 whole: a worker asks, a drafter writes the entry, the user answers it
/// through the CLI, and the row that waited is told of the option.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_posted_answered_and_carried_to_a_worker() {
    let (h, mut session, mut seq) = asked().await;

    let drafter = next_assign(&mut session).await;
    assert!(
        drafter
            .rendered_prompt
            .starts_with("# Write draft 1 of decision D-1\n"),
        "{}",
        drafter.rendered_prompt
    );
    answer_run(&mut session, &mut seq, &drafter, &draft_of("fundamental")).await;
    wait_for_event(&h, "decision.posted").await;

    let line = ["decision", "answer", "D-1", "--draft", "1", "--option", "A"];
    let by_driver = h.cli(&line).await.unwrap_err();
    assert!(
        by_driver.contains("so the driver cannot answer it"),
        "{by_driver}"
    );
    let with_note = [&line[..], &["--note", "keep it small"]].concat();
    h.cli_with("user.token", &with_note).await.unwrap();

    let worker = next_assign(&mut session).await;
    let prompt = &worker.rendered_prompt;
    assert!(
        prompt.starts_with("# T-2: use the store\n\nWrite to the store.\n"),
        "{prompt}"
    );
    let decided_by = "### D-1\n\nThe question:\n\n| which store?\n\nThe option, chosen by the \
                      user:\n\n| A: a title\n| \n| a summary\n";
    assert!(prompt.contains(decided_by), "{prompt}");
    assert!(prompt.contains("| keep it small\n"), "{prompt}");
    assert_eq!(
        decided(&h).await,
        [
            "task.created",
            "decision.raised",
            "task.created",
            "decision.posted",
            "judgment.recorded",
            "decision.answered",
            "task.created",
            "task.created",
            "decision.carried",
        ]
    );
}

/// Flow 2 §5: a judge reads the draft, and its word brings the option into force
/// with no command of a person. While `DEFAULTS_APPLY` holds the gate, the driver
/// gives the answer that it left open (F2-J93).
#[tokio::test(flavor = "multi_thread")]
async fn a_moderate_draft_is_judged_and_its_option_reaches_a_worker() {
    let (h, mut session, mut seq) = asked().await;
    let drafter = next_assign(&mut session).await;
    answer_run(&mut session, &mut seq, &drafter, &draft_of("moderate")).await;

    let judge = next_assign(&mut session).await;
    assert!(
        judge
            .rendered_prompt
            .starts_with("# Judge draft 1 of decision D-1\n"),
        "{}",
        judge.rendered_prompt
    );
    let status = h.cli(&["status"]).await.unwrap();
    assert!(status.contains(" judge D-1 draft 1 "), "{status}");
    let agrees = decisions::judge_answer(&decisions::verdict("agree", "moderate"));
    answer_run(&mut session, &mut seq, &judge, &agrees).await;
    let (how, event) = if knobs::DEFAULTS_APPLY {
        ("applied by default", "decision.defaulted")
    } else {
        // The first one is how the draft rates itself.
        wait_for_events(&h, "judgment.recorded", 2).await;
        let answer = ["decision", "answer", "D-1", "--draft", "1", "--option", "A"];
        h.cli(&answer).await.unwrap();
        ("chosen by the driver", "decision.answered")
    };

    let worker = next_assign(&mut session).await;
    let prompt = &worker.rendered_prompt;
    let decided_by = format!(
        "### D-1\n\nThe question:\n\n| which store?\n\nThe option, {how}:\n\n| A: a title\n| \n| a \
         summary\n"
    );
    assert!(prompt.contains(&decided_by), "{prompt}");
    assert_eq!(
        decided(&h).await,
        [
            "task.created",
            "decision.raised",
            "task.created",
            "decision.posted",
            "judgment.recorded",
            "judgment.recorded",
            event,
            "task.created",
            "task.created",
            "decision.carried",
        ]
    );
}

/// F2-J92: nobody asks any more, so the run of the judge is ended by its host. The
/// `Kill` is sent once: its ack settles nothing, and only the end of the run does.
#[tokio::test(flavor = "multi_thread")]
async fn a_judge_at_work_is_killed_when_the_user_answers() {
    let (h, mut session, mut seq) = asked().await;
    let drafter = next_assign(&mut session).await;
    answer_run(&mut session, &mut seq, &drafter, &draft_of("moderate")).await;
    let judge = next_assign(&mut session).await;
    start_run(&mut session, &mut seq, &judge).await;
    wait_for_event(&h, "attempt.started").await;

    let answer = ["decision", "answer", "D-1", "--draft", "1", "--option", "B"];
    h.cli_with("user.token", &answer).await.unwrap();

    let cmd_seq = loop {
        let msg = session.next().await.unwrap().expect("the session is open");
        if let Some(sent @ Cmd::Kill(_)) = msg.body {
            assert_eq!(sent, kill(&judge.job_id, "superseded"));
            break msg.cmd_seq;
        }
    };
    let applied = Body::CmdAck(pb::CmdAck { cmd_seq });
    for body in [applied, heartbeat(), heartbeat(), heartbeat()] {
        session.send(seq, Some(body)).await;
        assert_eq!(session.take(1).await, [ack(seq)]);
        seq += 1;
    }
}
