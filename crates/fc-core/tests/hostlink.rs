//! The `HostLink` server through a real `factory-core` process, called as a
//! daemon calls it: what `Register` and `Link` refuse, what a registration
//! answers, and how a session acks, replies to and ends on what it reads.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::*;
use fc_domain::model::{ReviewSubject, Taskless, TasklessWork, Tier, Work};
use fc_domain::payload::JobCreated;
use fc_domain::{JobId, knobs};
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
        protocol_minor: 2,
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

    assert_eq!(
        session.take(5).await,
        [ack(1), ack(1), ack(2), ack(4), ack_as("boot/1", 3)]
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
                input: "DaemonMsg".into(),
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
    for _ in 0..300 {
        if types(&h.events().await).contains(&type_name) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no {type_name} within 30 s:\n{}", h.log());
}

/// Waits until `core status` shows an alert of `kind`.
async fn wait_for_alert(h: &Harness, kind: &str) {
    let line = format!("\nalert {kind} ");
    for _ in 0..300 {
        if h.cli(&["status"]).await.unwrap().contains(&line) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no alert {kind} within 30 s:\n{}", h.log());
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
    h.stop().await;
    h.start(Some("accept-after-commit")).await;
    let mut before = client(&h).await;
    let (_, session) = link(&mut before, &token, register_request()).await;
    session.send(1, Some(stray_accept())).await;
    h.wait_exit().await;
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
    let remote = "/srv/git/factory-core.git";
    let (h, token) = enrolled_with(&format!("[remotes]\n\"{REPO}\" = \"{remote}\"\n"), &[]).await;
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
    session.send(2, result("J-72", "/srv/git/other.git")).await;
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
            ("J-72/1".to_owned(), "/srv/git/other.git".to_owned()),
            ("J-73/1".to_owned(), REPO.to_owned()),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleanup_owed_is_sent_once_to_its_host_and_to_no_other() {
    let (h, token) = enrolled(&[]).await;
    let daemon =
        daemon::StubDaemon::spawn(h.endpoint(), h.ca(), HOST, &token, h.fake.path().into());
    h.cli(TASK_ADD).await.unwrap();
    wait_for_event(&h, "result.received").await;
    // The host that ran the task goes away, so its cleanup stays owed.
    drop(daemon);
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
            wait_for_alert(&h, "relaunch-cap").await;
            h.cli(&["task", "unstick", "T-1", "--reason", "split this"])
                .await
                .unwrap();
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
