//! The size of a spooled message (flow 5 §3.2, F5-J53): what the spool
//! takes, what it makes of an entry from before the check, and what a run
//! is told about an update that is too large.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use std::path::Path;
use std::sync::Arc;

use fc_daemon::mcp::{Answer, Call, Desk};
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{
    Accept, BriefOp, BriefUpdate, Cause, DaemonMsg, Death, FinishedAttempt, Reject,
    Result as RunResult, daemon_msg::Body,
};
use prost::Message;
use serde_json::json;

fn accept(n: u32) -> Body {
    Body::Accept(Accept {
        job_id: format!("J-{n}"),
        attempt: 1,
    })
}

fn reject(detail_bytes: usize) -> Body {
    Body::Reject(Reject {
        job_id: "J-1".into(),
        attempt: 1,
        detail: "x".repeat(detail_bytes),
        ..Reject::default()
    })
}

fn result(payload_bytes: usize) -> Body {
    Body::Result(RunResult {
        job_id: "J-2".into(),
        attempt: 1,
        payload_json: vec![b'x'; payload_bytes],
        ..RunResult::default()
    })
}

fn update(value_bytes: usize) -> BriefUpdate {
    BriefUpdate {
        job_id: "J-3".into(),
        attempt: 1,
        request_id: "r-1".into(),
        ops: vec![BriefOp {
            op: 0,
            field: "next_step".into(),
            value_json: format!("\"{}\"", "x".repeat(value_bytes - 2)),
        }],
    }
}

/// The bodies of what a sender would send, in order.
fn bodies(spool: &Spool) -> Vec<Body> {
    spool
        .after(&|_| 0)
        .into_iter()
        .map(|m| m.body.unwrap())
        .collect()
}

/// The `Death` that a `Result` over the limit becomes.
fn left_out(message_bytes: usize) -> Body {
    Body::Death(Death {
        job_id: "J-2".into(),
        attempt: 1,
        cause: Cause::InvalidResult as i32,
        schema_errors_json: format!(
            "[\"the result is left out: its message was {message_bytes} bytes, and one message carries at most 1048576\"]"
        ),
        ..Death::default()
    })
}

#[test]
fn a_text_over_the_limit_is_spooled_cut_and_stays_cut_over_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let cut = |spool: &Spool| {
        let sent = bodies(spool);
        let [Body::Reject(first), second] = sent.as_slice() else {
            panic!("not a Reject and one more: {}", sent.len());
        };
        assert!(first.detail.len() < 524_288, "{}", first.detail.len());
        assert_eq!(
            first.detail.rsplit_once('…').map(|(_, note)| note.len()),
            Some(" [4475781 of 5000000 bytes cut]".len())
        );
        assert_eq!(*second, accept(2));
    };
    {
        let mut spool = Spool::open(dir.path(), "boot-a").unwrap();
        assert_eq!(spool.append(reject(5_000_000)).unwrap(), 1);
        assert_eq!(spool.append(accept(2)).unwrap(), 2);
        cut(&spool);
    }
    cut(&Spool::open(dir.path(), "boot-b").unwrap());
}

#[test]
fn a_result_over_the_limit_is_spooled_as_the_death_of_its_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let mut spool = Spool::open(dir.path(), "boot-a").unwrap();
    spool.append(result(2_000_000)).unwrap();

    // The message holds the time of the append, whose length varies.
    let sent = bodies(&spool);
    let [Body::Death(death)] = sent.as_slice() else {
        panic!("not one Death: {}", sent.len());
    };
    let bytes: usize = death
        .schema_errors_json
        .split(' ')
        .find_map(|word| word.parse().ok())
        .unwrap();
    assert!((2_000_030..2_000_050).contains(&bytes), "{bytes}");
    assert_eq!(sent, [left_out(bytes)]);
    assert_eq!(
        spool.finished(),
        [FinishedAttempt {
            job_id: "J-2".into(),
            attempt: 1,
            boot_id: "boot-a".into(),
            seq: 1
        }]
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0xf])
        .filter_map(|nibble| char::from_digit(nibble.into(), 16))
        .collect()
}

/// A series as a daemon without the size check left it on disk.
fn spooled_before_the_check(dir: &Path, boot_id: &str, bodies: Vec<Body>) -> Vec<usize> {
    let mut lines = String::new();
    let mut sizes = Vec::new();
    for (body, seq) in bodies.into_iter().zip(1..) {
        let msg = DaemonMsg {
            boot_id: boot_id.to_owned(),
            seq,
            ts_host: None,
            body: Some(body),
        };
        sizes.push(msg.encoded_len());
        lines.push_str(&json!({"seq": seq, "pb": hex(&msg.encode_to_vec())}).to_string());
        lines.push('\n');
    }
    std::fs::write(
        dir.join(format!("00000000000000000001-{boot_id}.jsonl")),
        lines,
    )
    .unwrap();
    sizes
}

/// Issue 56: a daemon sent the first entry of its spool first in every
/// session, and the core ended each session on it.
#[test]
fn an_entry_from_before_the_check_fits_once_the_spool_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let sizes = spooled_before_the_check(
        dir.path(),
        "boot-a",
        vec![
            result(5_400_000),
            Body::BriefUpdate(update(2_000_000)),
            accept(4),
        ],
    );

    let mut spool = Spool::open(dir.path(), "boot-b").unwrap();

    let sent = spool.after(&|_| 0);
    assert_eq!(
        sent.iter()
            .map(|m| (m.boot_id.as_str(), m.seq))
            .collect::<Vec<_>>(),
        [("boot-a", 1), ("boot-a", 2), ("boot-a", 3)]
    );
    assert!(sent.iter().all(|m| m.encoded_len() <= 1_048_576));
    assert_eq!(sent[0].body, Some(left_out(sizes[0])));
    let Some(Body::BriefUpdate(cut)) = &sent[1].body else {
        panic!("the update is no update any more");
    };
    // No JSON any more: the core refuses the update on the record.
    assert_eq!(
        cut.ops[0].value_json,
        format!("\"{}… [1737928 of 2000000 bytes cut]", "x".repeat(262_071))
    );
    assert_eq!(sent[2].body, Some(accept(4)));
    assert_eq!(spool.finished().len(), 1, "the attempt has still ended");

    // The ack of the entry that was stuck rewrites the file without it.
    spool.ack("boot-a", 1).unwrap();
    let reopened = Spool::open(dir.path(), "boot-c").unwrap();
    assert_eq!(
        bodies(&reopened),
        [sent[1].body.clone().unwrap(), accept(4)]
    );
}

fn desk(dir: &Path) -> (Arc<Desk>, Outbox) {
    let outbox = Outbox::new(Spool::open(&dir.join("spool"), "boot-a").unwrap());
    (Arc::new(Desk::new(outbox.clone(), "boot-a")), outbox)
}

#[tokio::test]
async fn an_update_over_the_limit_is_refused_to_the_run_with_both_sizes_and_takes_no_seq() {
    let dir = tempfile::tempdir().unwrap();
    let (desk, outbox) = desk(dir.path());
    let call = Call {
        job_id: "J-3".into(),
        attempt: 1,
        ops: json!([{"op": "set", "field": "next_step", "value": "x".repeat(1_999_998)}]),
    };
    let answer = desk.call(call, true).await;

    // The message holds the time of the call, whose length varies. Its
    // update alone is 2 000 040 bytes.
    let Answer::Refused { errors } = &answer else {
        panic!("not refused: {answer:?}");
    };
    let bytes: usize = errors[0]
        .split(' ')
        .find_map(|word| word.parse().ok())
        .unwrap();
    assert!((2_000_055..2_000_070).contains(&bytes), "{bytes}");
    assert_eq!(
        *errors,
        [format!(
            "the daemon could not spool the update: its message is {bytes} bytes, and one \
             message carries at most 1048576: send less in one update"
        )]
    );
    assert_eq!(outbox.spool().after(&|_| 0), []);
    assert_eq!(outbox.send(accept(1)).unwrap(), 1);
}

/// One such byte made the read of the file fail, and with it the start of
/// the daemon.
#[test]
fn a_line_that_is_no_text_is_skipped_like_one_that_is_no_json() {
    let dir = tempfile::tempdir().unwrap();
    spooled_before_the_check(dir.path(), "boot-a", vec![accept(1), accept(2)]);
    let file = dir.path().join("00000000000000000001-boot-a.jsonl");
    let lines = std::fs::read(&file).unwrap();
    let first_end = lines.iter().position(|b| *b == b'\n').unwrap() + 1;
    let mut torn = lines[..first_end].to_vec();
    torn.extend_from_slice(b"{\"seq\":9,\"pb\":\"\xff\xfe\"}\n");
    torn.extend_from_slice(&lines[first_end..]);
    std::fs::write(&file, torn).unwrap();

    let spool = Spool::open(dir.path(), "boot-b").unwrap();

    assert_eq!(bodies(&spool), [accept(1), accept(2)]);
}
