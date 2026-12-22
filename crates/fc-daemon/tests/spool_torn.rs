//! A spool append that fails part-way leaves part of a line in the file.
//! The write is cut short by this process's file size limit, which holds
//! for the whole process: each test here needs a process to itself, which
//! nextest gives it.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use fc_daemon::spool::Spool;
use fc_proto::hostlink::v1::{Accept, daemon_msg::Body};
use tokio::signal::unix::{SignalKind, signal};

fn accept(n: u32) -> Body {
    Body::Accept(Accept {
        job_id: format!("J-{n}"),
        attempt: 1,
    })
}

fn spool_file(dir: &Path) -> PathBuf {
    let mut files = std::fs::read_dir(dir).unwrap();
    files.next().unwrap().unwrap().path()
}

/// Sets this process's soft file size limit, in bytes or `unlimited`.
fn limit_file_size(to: &str) {
    let limited = Command::new("prlimit")
        .arg(format!("--pid={}", std::process::id()))
        .arg(format!("--fsize={to}:"))
        .status()
        .unwrap();
    assert!(limited.success(), "prlimit sets the file size limit");
}

fn jobs(spool: &Spool) -> Vec<(u64, String)> {
    spool
        .after(&|_| 0)
        .into_iter()
        .map(|m| match m.body {
            Some(Body::Accept(a)) => (m.seq, a.job_id),
            other => panic!("an accept: {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn the_line_written_after_a_torn_append_survives_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let mut spool = Spool::open(dir.path(), "boot-a").unwrap();
    spool.append(accept(1)).unwrap();
    let file = spool_file(dir.path());
    let whole = std::fs::metadata(&file).unwrap().len();
    // With SIGXFSZ handled, a write past the limit fails with EFBIG instead
    // of ending the process: ten bytes of the next line fit, the rest do not.
    let _xfsz = signal(SignalKind::from_raw(25)).unwrap();
    limit_file_size(&(whole + 10).to_string());

    let torn = spool.append(accept(2)).unwrap_err();
    let torn_len = std::fs::metadata(&file).unwrap().len();
    limit_file_size("unlimited");
    let next = spool.append(accept(3)).unwrap();

    assert_eq!(torn.raw_os_error(), Some(27), "{torn}");
    assert_eq!(torn_len, whole + 10, "the failed append left a part line");
    // The failed message was never spooled, so its seq goes to the next one.
    assert_eq!(next, 2);
    assert_eq!(jobs(&spool), [(1, "J-1".into()), (2, "J-3".into())]);
    drop(spool);
    let reloaded = Spool::open(dir.path(), "boot-b").unwrap();
    assert_eq!(jobs(&reloaded), [(1, "J-1".into()), (2, "J-3".into())]);
}

/// An ack rewrites the file, and the next tear is cut back to what the
/// rewrite left.
#[tokio::test]
async fn a_torn_append_after_an_ack_is_cut_back_to_the_rewritten_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut spool = Spool::open(dir.path(), "boot-a").unwrap();
    spool.append(accept(1)).unwrap();
    spool.append(accept(2)).unwrap();
    spool.ack("boot-a", 1).unwrap();
    let whole = std::fs::metadata(spool_file(dir.path())).unwrap().len();
    let _xfsz = signal(SignalKind::from_raw(25)).unwrap();
    limit_file_size(&(whole + 10).to_string());

    spool.append(accept(3)).unwrap_err();
    limit_file_size("unlimited");
    spool.append(accept(4)).unwrap();

    drop(spool);
    let reloaded = Spool::open(dir.path(), "boot-b").unwrap();
    assert_eq!(jobs(&reloaded), [(2, "J-2".into()), (3, "J-4".into())]);
}
