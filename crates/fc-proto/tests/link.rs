//! `link::fit`: what a message over the link's limit becomes. And what an error of the
//! link says.

use fc_proto::hostlink::v1::{
    Accept, ApiError, Attachment, BranchAttestation, BriefOp, BriefUpdate, Cause, CleanupDone,
    CmdAck, CoreMsg, DaemonMsg, Death, Directive, DirectiveDelivered, Exit, Heartbeat, KeptPath,
    LimitError, Reject, ResourceSample, Result as RunResult, ResultResume, RuntimeEvent,
    RuntimeInfo, SessionInit, Started, TokenRequest, ToolResult, ToolUse, Turn, UsageProbe,
    UsageSample, core_msg, daemon_msg::Body, runtime_event::Kind,
};
use fc_proto::link::{
    DAEMON_MSG_MAX, Fitted, MESSAGE_MAX, Oversize, RESULT_PAYLOAD_MAX, fit, size, too_deep,
    unreadable, whole,
};
use prost::Message;

fn msg(body: Body) -> DaemonMsg {
    DaemonMsg {
        body: Some(body),
        ..DaemonMsg::default()
    }
}

fn reject(job_id: String, detail: String) -> DaemonMsg {
    msg(Body::Reject(Reject {
        job_id,
        detail,
        ..Reject::default()
    }))
}

fn rejected(msg: DaemonMsg) -> (String, String) {
    let Some(Body::Reject(reject)) = msg.body else {
        panic!("no Reject: {:?}", msg.body.is_some());
    };
    (reject.job_id, reject.detail)
}

/// A tag and a length, a byte each, before the text of a field.
#[test]
fn the_size_of_a_message_is_what_it_takes_on_the_link() {
    let kept = KeptPath {
        path: "src/lib.rs".into(),
        ..KeptPath::default()
    };

    assert_eq!((size(&KeptPath::default()), size(&kept)), (0, 12));
}

#[test]
fn the_limits_are_a_mebibyte_to_send_and_sixteen_to_read() {
    assert_eq!(
        (DAEMON_MSG_MAX, RESULT_PAYLOAD_MAX, MESSAGE_MAX),
        (1_048_576, 983_040, 16_777_216)
    );
}

/// F5-J90. A bracket inside a string opens nothing, also behind an escaped
/// quote.
#[test]
fn the_levels_of_a_json_text_are_its_open_arrays_and_objects() {
    let wrapped = |inner: &str, levels: usize| {
        let half = levels / 2;
        ["{\"k\":[".repeat(half), inner.to_owned(), "]}".repeat(half)].concat()
    };
    let told = |levels: usize| {
        Some(format!(
            "it is nested {levels} levels deep, and JSON of at most 64 levels is carried"
        ))
    };

    for (inner, more) in [
        ("1", 0),
        ("[],[],{}", 1),
        (r#""[[[{{{""#, 0),
        (r#""\"[[[", "\\", []"#, 1),
        (r#""\\\"[[", [[]], "a""#, 2),
    ] {
        assert_eq!(too_deep("it", wrapped(inner, 64 - 2).as_bytes()), None);
        assert_eq!(
            too_deep("it", wrapped(inner, 64).as_bytes()),
            if more == 0 { None } else { told(64 + more) }
        );
        assert_eq!(
            too_deep("it", wrapped(inner, 66).as_bytes()),
            told(66 + more)
        );
    }
    // No JSON: its parser says what is wrong with it.
    assert_eq!(too_deep("it", b"]]]]\\[1"), None);
    assert_eq!(too_deep("it", b""), None);
    assert_eq!(too_deep("it", "[".repeat(65).as_bytes()), told(65));
}

#[test]
fn a_message_of_exactly_the_limit_is_left_as_it_is() {
    let mut at_limit = reject("J-1".into(), "x".repeat(1_048_563));
    assert_eq!(at_limit.encoded_len(), DAEMON_MSG_MAX);
    let before = at_limit.clone();
    assert_eq!(fit(&mut at_limit), None);
    assert_eq!(at_limit, before);
}

#[test]
fn one_byte_over_the_limit_cuts_the_long_text_and_says_by_how_much() {
    let mut over = reject("J-1".into(), "x".repeat(1_048_564));
    assert_eq!(
        fit(&mut over),
        Some(Oversize {
            bytes: 1_048_577,
            now: Fitted::Cut
        })
    );
    // Two texts share the 1 048 566 bytes that the rest leaves.
    assert_eq!(
        rejected(over),
        (
            "J-1".to_owned(),
            format!("{}… [524345 of 1048564 bytes cut]", "x".repeat(524_219))
        )
    );
}

#[test]
fn a_text_of_exactly_its_share_is_not_cut() {
    let mut over = reject("j".repeat(524_282), "d".repeat(1_500_000));
    assert_eq!(
        fit(&mut over).map(|oversize| oversize.now),
        Some(Fitted::Cut)
    );
    assert_eq!(
        rejected(over),
        (
            "j".repeat(524_282),
            format!("{}… [975782 of 1500000 bytes cut]", "d".repeat(524_218))
        )
    );
}

#[test]
fn a_text_is_cut_at_a_character_boundary() {
    let text = format!("x{}xxx", "€".repeat(349_520));
    assert_eq!(text.len(), 1_048_564);
    let mut over = reject("J-1".into(), text);
    fit(&mut over);
    assert_eq!(
        rejected(over).1,
        format!("x{}… [524346 of 1048564 bytes cut]", "€".repeat(174_739))
    );
}

#[test]
fn a_result_over_the_limit_becomes_a_death_that_names_both_sizes() {
    let exit = Some(Exit {
        code: Some(0),
        signal: None,
        runtime_subtype: "success".into(),
    });
    let mut result = msg(Body::Result(RunResult {
        job_id: "J-7".into(),
        attempt: 2,
        payload_json: vec![b'x'; 2_000_000],
        exit: exit.clone(),
        raw_tail_ref: "tail-1".into(),
        result_resumed: true,
        ..RunResult::default()
    }));
    result.boot_id = "boot-1".into();
    result.seq = 9;
    assert_eq!(
        fit(&mut result),
        Some(Oversize {
            bytes: 2_000_049,
            now: Fitted::Death
        })
    );
    assert_eq!(
        result,
        DaemonMsg {
            boot_id: "boot-1".into(),
            seq: 9,
            ts_host: None,
            body: Some(Body::Death(Death {
                job_id: "J-7".into(),
                attempt: 2,
                cause: Cause::InvalidResult as i32,
                exit,
                schema_errors_json: "[\"the result is left out: its message was 2000049 bytes, \
                    and one message carries at most 1048576\"]"
                    .into(),
                raw_tail_ref: "tail-1".into(),
                ..Death::default()
            })),
        }
    );
}

/// A text of 600 000 bytes: two of them are over the limit.
fn long() -> String {
    "y".repeat(600_000)
}

fn event(kind: Kind) -> Body {
    Body::RuntimeEvent(RuntimeEvent {
        job_id: long(),
        kind: Some(kind),
        ..RuntimeEvent::default()
    })
}

/// Each kind of message with every text long, and how many texts it has.
fn every_kind() -> Vec<(Body, usize)> {
    let twice = || long().repeat(2);
    vec![
        (
            Body::Accept(Accept {
                job_id: twice(),
                attempt: 1,
            }),
            1,
        ),
        (
            Body::Started(Started {
                job_id: long(),
                worktree_path: long(),
                branch: long(),
                base_sha: long(),
                ..Started::default()
            }),
            4,
        ),
        (
            event(Kind::Init(SessionInit {
                session_ref: long(),
                model: long(),
                tools: vec![long(), long()],
            })),
            5,
        ),
        (
            event(Kind::ToolUse(ToolUse {
                tool: long(),
                tool_use_id: long(),
            })),
            3,
        ),
        (
            event(Kind::ToolResult(ToolResult {
                tool_use_id: long(),
            })),
            2,
        ),
        (
            event(Kind::LimitError(LimitError {
                window: long(),
                reset_at: None,
            })),
            2,
        ),
        (
            event(Kind::ApiError(ApiError {
                r#type: long(),
                status: 529,
            })),
            2,
        ),
        (
            event(Kind::DirectiveDelivered(DirectiveDelivered {
                channel: long(),
            })),
            2,
        ),
        (
            event(Kind::ResultResume(ResultResume {
                errors: vec![long(), long()],
                context_tokens: 1,
            })),
            3,
        ),
        (
            Body::RuntimeEvent(RuntimeEvent {
                job_id: twice(),
                kind: Some(Kind::Turn(Turn::default())),
                ..RuntimeEvent::default()
            }),
            1,
        ),
        (
            Body::RuntimeEvent(RuntimeEvent {
                job_id: twice(),
                ..RuntimeEvent::default()
            }),
            1,
        ),
        (
            Body::ResourceSample(ResourceSample {
                job_id: twice(),
                ..ResourceSample::default()
            }),
            1,
        ),
        (
            Body::BriefUpdate(BriefUpdate {
                job_id: long(),
                attempt: 1,
                request_id: long(),
                ops: vec![BriefOp {
                    op: 0,
                    field: long(),
                    value_json: long(),
                }],
            }),
            4,
        ),
        (
            Body::Death(Death {
                job_id: long(),
                schema_errors_json: long(),
                raw_tail_ref: long(),
                exit: Some(Exit {
                    code: None,
                    signal: None,
                    runtime_subtype: long(),
                }),
                wip_push: Some(BranchAttestation {
                    repo: long(),
                    branch: long(),
                    remote_head_sha: long(),
                    read_at: None,
                    absent: false,
                }),
                ..Death::default()
            }),
            7,
        ),
        (
            Body::Death(Death {
                job_id: twice(),
                ..Death::default()
            }),
            1,
        ),
        (
            Body::Heartbeat(Heartbeat {
                load: None,
                runtimes: vec![RuntimeInfo {
                    runtime: long(),
                    version: long(),
                    probe_detail: long(),
                    ..RuntimeInfo::default()
                }],
            }),
            3,
        ),
        (
            Body::UsageSample(UsageSample {
                pool: long(),
                job_id: long(),
                ..UsageSample::default()
            }),
            2,
        ),
        (
            Body::TokenRequest(TokenRequest {
                job_id: twice(),
                attempt: 1,
            }),
            1,
        ),
        (
            Body::Attachment(Attachment {
                id: long(),
                job_id: long(),
                kind: long(),
                ..Attachment::default()
            }),
            3,
        ),
        (
            Body::CleanupDone(CleanupDone {
                task_id: long(),
                removed: vec![long()],
                kept: vec![KeptPath {
                    path: long(),
                    reason: long(),
                }],
            }),
            4,
        ),
        (
            Body::UsageProbe(UsageProbe {
                pool: long(),
                detail: long(),
                ..UsageProbe::default()
            }),
            2,
        ),
    ]
}

#[test]
fn every_text_of_every_kind_of_message_is_cut_until_the_message_fits() {
    for (body, texts) in every_kind() {
        let mut over = msg(body);
        let fitted = fit(&mut over).map(|oversize| oversize.now);
        let shown = format!("{over:?}");
        let kind = shown.get(..90).unwrap_or(&shown);
        assert_eq!(fitted, Some(Fitted::Cut), "{kind}");
        assert_eq!(shown.matches(" bytes cut]").count(), texts, "{kind}");
        assert!(over.encoded_len() <= DAEMON_MSG_MAX, "{kind}");
        assert_eq!(fit(&mut over), None, "{kind}");
    }
}

/// `paths` paths of 200 bytes each.
fn removed(paths: usize) -> DaemonMsg {
    msg(Body::CleanupDone(CleanupDone {
        removed: vec!["p".repeat(200); paths],
        ..CleanupDone::default()
    }))
}

#[test]
fn a_share_of_128_bytes_is_the_least_that_is_cut() {
    let mut over = removed(8_003);
    assert_eq!(
        fit(&mut over).map(|oversize| oversize.now),
        Some(Fitted::Cut)
    );
    let Some(Body::CleanupDone(done)) = over.body else {
        panic!("no CleanupDone");
    };
    assert_eq!(
        done.removed,
        vec![format!("{}… [136 of 200 bytes cut]", "p".repeat(64)); 8_003]
    );
}

#[test]
fn a_message_whose_texts_get_less_than_128_bytes_each_keeps_no_body() {
    let mut over = removed(8_004);
    over.boot_id = "boot-1".into();
    over.seq = 4;
    let bytes = over.encoded_len();
    assert_eq!(
        fit(&mut over),
        Some(Oversize {
            bytes,
            now: Fitted::Emptied
        })
    );
    assert_eq!(
        over,
        DaemonMsg {
            boot_id: "boot-1".into(),
            seq: 4,
            ts_host: None,
            body: None
        }
    );
}

#[test]
fn bytes_that_are_no_text_leave_no_room_and_no_body() {
    let mut over = msg(Body::Attachment(Attachment {
        data: vec![0; 1_100_000],
        ..Attachment::default()
    }));
    assert_eq!(
        fit(&mut over).map(|oversize| oversize.now),
        Some(Fitted::Emptied)
    );
    assert_eq!(over.body, None);
}

#[test]
fn a_body_without_texts_under_a_boot_id_over_the_limit_is_left_out() {
    let mut over = msg(Body::CmdAck(CmdAck { cmd_seq: 3 }));
    over.boot_id = "b".repeat(1_100_000);
    assert_eq!(
        fit(&mut over),
        Some(Oversize {
            bytes: 1_100_009,
            now: Fitted::Emptied
        })
    );
    assert_eq!((over.boot_id.len(), over.body), (1_100_000, None));
}

#[test]
fn a_message_without_texts_fits() {
    assert_eq!(fit(&mut msg(Body::CmdAck(CmdAck { cmd_seq: 3 }))), None);
}

#[test]
fn an_oversize_reads_as_a_sentence() {
    let said = |now| {
        Oversize {
            bytes: 5_400_000,
            now,
        }
        .to_string()
    };
    assert_eq!(
        [
            said(Fitted::Cut),
            said(Fitted::Death),
            said(Fitted::Emptied)
        ],
        [
            "5400000 bytes, and one message carries at most 1048576: its texts are cut",
            "5400000 bytes, and one message carries at most 1048576: its result is left out, and it is a death that says so",
            "5400000 bytes, and one message carries at most 1048576: its body is left out",
        ]
    );
}

fn directive(text_bytes: usize) -> CoreMsg {
    CoreMsg {
        cmd_seq: 1,
        body: Some(core_msg::Body::Directive(Directive {
            text: "x".repeat(text_bytes),
            ..Directive::default()
        })),
    }
}

#[test]
fn a_message_is_unreadable_from_one_byte_over_what_its_reader_takes() {
    let at_limit = directive(16_777_204);
    assert_eq!(at_limit.encoded_len(), MESSAGE_MAX);
    assert_eq!(unreadable(&at_limit), None);
    assert_eq!(unreadable(&directive(16_777_205)), Some(16_777_217));
}

#[derive(Debug)]
struct Failed(&'static str, Option<Box<Self>>);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Failed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.1.as_deref().map(|cause| cause as _)
    }
}

#[test]
fn an_error_is_told_with_its_causes_and_each_of_them_once() {
    let refused = Failed("connection refused", None);
    let tcp = Failed("tcp: connection refused", Some(Box::new(refused)));
    let transport = Failed("transport error", Some(Box::new(tcp)));

    assert_eq!(
        whole(&transport),
        "transport error: tcp: connection refused"
    );
}
