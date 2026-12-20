//! The spool (flow 5 §3.2, J83) and the attempt ledger (§2.3) across a
//! restart, as a daemon sees them: reopen the same directory.

use fc_daemon::ledger::{AttemptKey, AttemptRecord, Ledger, Phase, Placed};
use fc_daemon::spool::Spool;
use fc_proto::hostlink::v1::{
    Accept, CmdAck, Death, FinishedAttempt, Result as RunResult, SpoolCursor, daemon_msg::Body,
};

fn accept(n: u32) -> Body {
    Body::Accept(Accept {
        job_id: format!("J-{n}"),
        attempt: 1,
    })
}

/// (boot_id, seq, job_id) of what a sender would send after the cursors.
fn pending(s: &Spool, sent: &dyn Fn(&str) -> u64) -> Vec<(String, u64, String)> {
    s.after(sent)
        .into_iter()
        .map(|m| {
            let job = match m.body {
                Some(Body::Accept(a)) => a.job_id,
                Some(Body::CmdAck(c)) => format!("cmd{}", c.cmd_seq),
                other => format!("{other:?}"),
            };
            (m.boot_id, m.seq, job)
        })
        .collect()
}

#[test]
fn seqs_are_gap_free_per_boot_and_an_ack_drops_the_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Spool::open(dir.path(), "boot-a").unwrap();
    assert_eq!(s.append(accept(1)).unwrap(), 1);
    assert_eq!(s.append(Body::CmdAck(CmdAck { cmd_seq: 7 })).unwrap(), 2);
    assert_eq!(s.append(accept(3)).unwrap(), 3);
    s.ack("boot-a", 2).unwrap();
    assert_eq!(
        pending(&s, &|_| 0),
        vec![("boot-a".into(), 3, "J-3".into())]
    );
    assert_eq!(
        s.cursors(),
        vec![SpoolCursor {
            boot_id: "boot-a".into(),
            last_seq: 3
        }]
    );
}

#[test]
fn a_restart_replays_the_old_series_first_under_its_own_boot_id() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Spool::open(dir.path(), "boot-a").unwrap();
        for n in 1..=3 {
            s.append(accept(n)).unwrap();
        }
        s.ack("boot-a", 1).unwrap();
        // The process dies here: no flush, no clean shutdown.
    }
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut s = Spool::open(dir.path(), "boot-b").unwrap();
    assert_eq!(s.append(accept(9)).unwrap(), 1);
    assert_eq!(
        pending(&s, &|_| 0),
        vec![
            ("boot-a".into(), 2, "J-2".into()),
            ("boot-a".into(), 3, "J-3".into()),
            ("boot-b".into(), 1, "J-9".into()),
        ]
    );
    assert_eq!(
        s.cursors(),
        vec![
            SpoolCursor {
                boot_id: "boot-a".into(),
                last_seq: 3
            },
            SpoolCursor {
                boot_id: "boot-b".into(),
                last_seq: 1
            },
        ]
    );
    // The core acks the old series in full: its file goes away.
    s.ack("boot-a", 3).unwrap();
    assert_eq!(
        s.cursors(),
        vec![SpoolCursor {
            boot_id: "boot-b".into(),
            last_seq: 1
        }]
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    // A sender that already sent boot-b seq 1 has nothing left.
    assert_eq!(pending(&s, &|b| if b == "boot-b" { 1 } else { 0 }), vec![]);
}

#[test]
fn the_unacked_results_and_deaths_are_the_finished_attempts_of_every_series() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Spool::open(dir.path(), "boot-a").unwrap();
        s.append(accept(1)).unwrap();
        s.append(Body::Result(RunResult {
            job_id: "J-1".into(),
            attempt: 1,
            ..RunResult::default()
        }))
        .unwrap();
    }
    let mut s = Spool::open(dir.path(), "boot-b").unwrap();
    s.append(Body::Death(Death {
        job_id: "J-2".into(),
        attempt: 3,
        ..Death::default()
    }))
    .unwrap();
    let finished = |job_id: &str, attempt, boot_id: &str, seq| FinishedAttempt {
        job_id: job_id.into(),
        attempt,
        boot_id: boot_id.into(),
        seq,
    };

    let unacked = s.finished();
    s.ack("boot-a", 2).unwrap();
    let after_the_ack = s.finished();

    assert_eq!(
        unacked,
        vec![
            finished("J-1", 1, "boot-a", 2),
            finished("J-2", 3, "boot-b", 1)
        ]
    );
    assert_eq!(after_the_ack, vec![finished("J-2", 3, "boot-b", 1)]);
}

#[test]
fn a_torn_last_line_is_dropped_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Spool::open(dir.path(), "boot-a").unwrap();
        s.append(accept(1)).unwrap();
    }
    let file = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("{\"seq\":2,\"pb\":\"0a06");
    std::fs::write(&file, text).unwrap();
    let s = Spool::open(dir.path(), "boot-b").unwrap();
    assert_eq!(
        pending(&s, &|_| 0),
        vec![("boot-a".into(), 1, "J-1".into())]
    );
}

#[test]
fn the_ledger_survives_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let key = AttemptKey {
        job_id: "J-4".into(),
        attempt: 2,
    };
    let rec = AttemptRecord {
        key: key.clone(),
        task_id: "T-1".into(),
        repo: "o/r".into(),
        phase: Phase::Started {
            placed: Placed {
                worktree: "/w/T-1/a2".into(),
                branch: "task/T-1".into(),
                base_sha: "abc".into(),
            },
            pgid: 4242,
            pid: 4242,
            started_at_ms: 1,
        },
    };
    {
        let l = Ledger::open(dir.path()).unwrap();
        l.put(&rec).unwrap();
        l.set_last_cmd_seq(17).unwrap();
    }
    let l = Ledger::open(dir.path()).unwrap();
    assert_eq!(l.get(&key).unwrap(), Some(rec.clone()));
    assert_eq!(
        l.get(&AttemptKey {
            job_id: "J-4".into(),
            attempt: 3
        })
        .unwrap(),
        None
    );
    assert_eq!(l.all().unwrap(), vec![rec]);
    assert_eq!(l.last_cmd_seq().unwrap(), 17);
}
