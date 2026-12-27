use fc_proto::hostlink::v1 as hostlink;
use fc_proto::operator::v1 as operator;
use prost::Message;

#[test]
fn a_daemon_message_survives_the_wire() {
    let sent = hostlink::DaemonMsg {
        boot_id: "boot-1".into(),
        seq: 7,
        ts_host: Some(prost_types::Timestamp {
            seconds: 1_797_000_000,
            nanos: 0,
        }),
        body: Some(hostlink::daemon_msg::Body::UsageSample(
            hostlink::UsageSample {
                pool: "subscription:test".into(),
                five_h_pct: 37.0,
                seven_d_pct: 12.5,
                five_h_resets_at: None,
                seven_d_resets_at: None,
                sampled_at: None,
                source: hostlink::usage_sample::Source::JobStream as i32,
                job_id: "J-5".into(),
                attempt: 2,
            },
        )),
    };

    let received = hostlink::DaemonMsg::decode(sent.encode_to_vec().as_slice()).unwrap();

    assert_eq!(received, sent);
}

#[test]
fn a_limit_error_travels_as_a_runtime_event() {
    let sent = hostlink::RuntimeEvent {
        job_id: "J-5".into(),
        attempt: 1,
        job_seq: 3,
        kind: Some(hostlink::runtime_event::Kind::LimitError(
            hostlink::LimitError {
                window: "seven_day".into(),
                reset_at: Some(prost_types::Timestamp {
                    seconds: 1_797_100_000,
                    nanos: 0,
                }),
            },
        )),
    };

    let received = hostlink::RuntimeEvent::decode(sent.encode_to_vec().as_slice()).unwrap();

    assert_eq!(received, sent);
}

/// A core from before the list has `optional int64 crash_loop = 5` and refuses a packed
/// list there: `invalid wire type`.
#[test]
fn a_crash_loop_is_sent_as_the_core_from_before_the_list_reads_it() {
    let one = operator::SurgeryOpenRequest {
        crash_loops: vec![7],
        ..operator::SurgeryOpenRequest::default()
    };
    // Field 5 as one number, and the number.
    assert_eq!(one.encode_to_vec(), [5 << 3, 7]);
}

/// The service paths are the wire contract daemons and the CLI dial.
#[test]
fn the_services_keep_their_wire_names() {
    use tonic::server::NamedService;
    assert_eq!(
        <hostlink::host_link_server::HostLinkServer<()> as NamedService>::NAME,
        "factory.hostlink.v1.HostLink"
    );
    assert_eq!(
        <operator::operator_server::OperatorServer<()> as NamedService>::NAME,
        "factory.operator.v1.Operator"
    );
}

/// J106: field 13 of `RegisterRequest`, with the place of the terminal
/// message in the daemon's spool.
#[test]
fn a_register_names_a_finished_attempt_in_field_13() {
    let sent = hostlink::RegisterRequest {
        finished: vec![hostlink::FinishedAttempt {
            job_id: "J-5".into(),
            attempt: 1,
            boot_id: "b1".into(),
            seq: 7,
        }],
        ..Default::default()
    };

    let bytes = sent.encode_to_vec();

    assert_eq!(
        bytes,
        [
            0x6a, 13, // field 13, length-delimited
            0x0a, 3, b'J', b'-', b'5', // job_id
            0x10, 1, // attempt
            0x1a, 2, b'b', b'1', // boot_id
            0x20, 7, // seq
        ]
    );
    assert_eq!(
        hostlink::RegisterRequest::decode(bytes.as_slice()).unwrap(),
        sent
    );
}
