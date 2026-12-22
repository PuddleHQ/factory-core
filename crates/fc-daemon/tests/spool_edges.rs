//! The edges of the spool, the ledger and the stream parser: what a reopen
//! skips or deletes, acks that change nothing, records that cannot be read,
//! and lines that are not JSON.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use std::time::{Duration, UNIX_EPOCH};

use fc_daemon::ledger::{AttemptKey, AttemptRecord, Ledger, Phase, Placed};
use fc_daemon::spool::Spool;
use fc_daemon::stream::{Out, StreamParser, Verdict, verdict};
use fc_proto::hostlink::v1::{
    Accept, Cause, SpoolCursor, Turn, daemon_msg::Body, runtime_event::Kind,
};
use serde_json::json;

fn accept(n: u32) -> Body {
    Body::Accept(Accept {
        job_id: format!("J-{n}"),
        attempt: 1,
    })
}

fn files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_reopen_skips_a_file_without_a_boot_id_and_deletes_an_emptied_series() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("stray.jsonl"), "").unwrap();
    std::fs::write(dir.path().join("00000000000000000001-boot-a.jsonl"), "").unwrap();

    let s = Spool::open(dir.path(), "boot-b").unwrap();

    assert_eq!(
        s.cursors(),
        vec![SpoolCursor {
            boot_id: "boot-b".into(),
            last_seq: 0
        }]
    );
    let left = files(dir.path());
    assert_eq!(left.len(), 2, "{left:?}");
    assert_eq!(left[1], "stray.jsonl");
    assert!(left[0].ends_with("-boot-b.jsonl"), "{left:?}");
}

#[test]
fn an_ack_of_another_boot_or_of_nothing_new_leaves_the_spool_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Spool::open(dir.path(), "boot-a").unwrap();
    s.append(accept(1)).unwrap();
    s.append(accept(2)).unwrap();
    s.ack("boot-a", 1).unwrap();
    let file = dir.path().join(&files(dir.path())[0]);
    let before = std::fs::read_to_string(&file).unwrap();

    s.ack("boot-z", 2).unwrap();
    s.ack("boot-a", 1).unwrap();

    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert_eq!(
        s.after(&|_| 0)
            .into_iter()
            .map(|m| (m.seq, m.body.unwrap()))
            .collect::<Vec<_>>(),
        vec![(2, accept(2))]
    );
}

fn key(job: &str) -> AttemptKey {
    AttemptKey {
        job_id: job.into(),
        attempt: 1,
    }
}

#[test]
fn the_ledger_lists_only_records_and_fails_on_a_record_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let l = Ledger::open(dir.path()).unwrap();
    let rec = AttemptRecord {
        key: key("J-1"),
        task_id: "T-1".into(),
        repo: "o/r".into(),
        phase: Phase::Assigned,
    };
    l.put(&rec).unwrap();
    std::fs::write(dir.path().join("attempts/.J-2.a1.json.tmp"), "{").unwrap();
    std::fs::create_dir(dir.path().join("attempts/J-3.a1.json")).unwrap();

    assert_eq!(
        l.get(&key("J-3")).unwrap_err().kind(),
        std::io::ErrorKind::IsADirectory
    );
    assert_eq!(
        l.all().unwrap_err().kind(),
        std::io::ErrorKind::IsADirectory
    );
    std::fs::remove_dir(dir.path().join("attempts/J-3.a1.json")).unwrap();
    assert_eq!(l.all().unwrap(), vec![rec]);

    std::fs::create_dir(dir.path().join("last_cmd_seq")).unwrap();
    assert_eq!(
        l.last_cmd_seq().unwrap_err().kind(),
        std::io::ErrorKind::IsADirectory
    );
}

#[test]
fn only_a_placed_phase_has_a_worktree() {
    let placed = Placed {
        worktree: "/w/T-1/a1".into(),
        branch: "task/T-1".into(),
        base_sha: "abc".into(),
    };
    let phases = [
        Phase::Assigned,
        Phase::Rejected {
            reason: 1,
            detail: "full".into(),
        },
        Phase::Accepted {
            placed: placed.clone(),
        },
        Phase::Ended { placed: None },
    ];
    assert_eq!(
        phases.iter().map(Phase::placed).collect::<Vec<_>>(),
        [None, None, Some(&placed), None]
    );
}

#[test]
fn a_line_that_is_not_json_still_takes_a_job_seq() {
    let mut p = StreamParser::default();
    let now = UNIX_EPOCH + Duration::from_secs(1);

    assert_eq!(p.feed("not json", now), vec![]);
    assert_eq!(p.next_line(), 1);
}

#[test]
fn the_errors_a_result_names_are_the_ones_the_resume_carries() {
    let mut p = StreamParser::default();
    let now = UNIX_EPOCH + Duration::from_secs(1);
    p.feed(
        &json!({"type": "system", "subtype": "init", "session_id": "s-1"}).to_string(),
        now,
    );
    p.feed(
        &json!({"type": "result", "subtype": "error_during_execution",
            "errors": ["the tool failed", 7]})
        .to_string(),
        now,
    );

    assert_eq!(
        verdict(&p, None, None, 1000),
        Verdict::Resume {
            errors: vec!["the tool failed".into()],
            context_tokens: 0
        }
    );
    assert_eq!(
        verdict(&p, None, Some(&[]), 1000),
        Verdict::Death {
            cause: Cause::InvalidResult,
            limit_reset_at: None,
            errors: vec!["the tool failed".into()]
        }
    );
}

#[test]
fn a_resumed_parser_continues_the_session_lines_and_turns_but_not_the_result() {
    let mut p = StreamParser::default();
    let now = UNIX_EPOCH + Duration::from_secs(1);
    let turn = |id: &str| {
        json!({"type": "assistant", "message": {"id": id, "usage": {"input_tokens": 1}}})
            .to_string()
    };
    p.feed(
        &json!({"type": "system", "subtype": "init", "session_id": "s-1"}).to_string(),
        now,
    );
    p.feed(&turn("m-1"), now);
    p.feed(
        &json!({"type": "result", "subtype": "success"}).to_string(),
        now,
    );

    let mut next = StreamParser::continuing(&p);

    assert_eq!(
        (
            next.session_ref.as_deref(),
            next.next_line(),
            next.result.is_none()
        ),
        (Some("s-1"), 3, true)
    );
    let Some(Out::Event { job_seq, kind }) = next.feed(&turn("m-2"), now).pop() else {
        panic!("a turn")
    };
    assert_eq!(
        (job_seq, kind),
        (
            3,
            Kind::Turn(Turn {
                turn_no: 2,
                input_tokens: 1,
                context_tokens: 1,
                ..Turn::default()
            })
        )
    );
}
