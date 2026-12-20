//! A `brief_update` the daemon cannot spool is refused, not left pending.
//! The spool's write fails because this test process may write no file
//! larger than its spool already is. The limit holds for the whole process,
//! so this test has a binary to itself.

use std::process::Command;

use fc_daemon::mcp::{Answer, Call, Desk};
use fc_daemon::spool::{Outbox, Spool};
use serde_json::json;
use tokio::signal::unix::{SignalKind, signal};

#[tokio::test]
async fn a_call_the_spool_cannot_hold_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let outbox = Outbox::new(Spool::open(&dir.path().join("spool"), "boot-a").unwrap());
    let desk = Desk::new(outbox.clone(), "boot-a");
    // With SIGXFSZ handled, a write past the limit fails with EFBIG instead
    // of ending the process.
    let _xfsz = signal(SignalKind::from_raw(25)).unwrap();
    let limited = Command::new("prlimit")
        .arg(format!("--pid={}", std::process::id()))
        .arg("--fsize=0:")
        .status()
        .unwrap();
    assert!(
        limited.success(),
        "prlimit sets this process's file size limit"
    );

    let answer = desk
        .call(
            Call {
                job_id: "J-1".into(),
                attempt: 1,
                ops: json!([{"op": "set", "field": "next_step", "value": "ship"}]),
            },
            true,
        )
        .await;

    assert_eq!(
        answer,
        Answer::Refused {
            errors: vec![
                "the daemon could not spool the update: File too large (os error 27)".into()
            ]
        }
    );
    assert_eq!(outbox.spool().after(&|_| 0).len(), 0);
}
