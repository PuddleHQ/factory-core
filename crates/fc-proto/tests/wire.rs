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
