//! An attempt whose end cannot be spooled has not ended. The spool write is
//! failed by this process's file size limit, set to the size the spool file
//! already has: the ledger's small files still fit. The limit holds for the
//! whole process and for every child it starts, so this test has a binary to
//! itself, under `cargo test` as under nextest.

use std::sync::Arc;
use std::time::Duration;

use fc_daemon::attempt::{self, Ctx, Procs};
use fc_daemon::config::Config;
use fc_daemon::cred::Creds;
use fc_daemon::ledger::{AttemptKey, AttemptRecord, Ledger, Phase, Placed};
use fc_daemon::mcp::Desk;
use fc_daemon::runtime::Runtimes;
use fc_daemon::spool::{Outbox, Spool};
use fc_proto::hostlink::v1::{Accept, Cause, daemon_msg::Body};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::test]
async fn an_attempt_whose_end_cannot_be_spooled_stays_live() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let config = d.join("daemon.toml");
    std::fs::write(
        &config,
        format!(
            r#"core_url = "https://localhost:1"
ca_cert = "{d}/ca.pem"
host_id = "h-test"
host_token_file = "{d}/host.token"
state_dir = "{d}/state"
work_root = "{d}/work"
mirror_root = "{d}/mirrors"
"#,
            d = d.display()
        ),
    )
    .unwrap();
    let cfg = Config::load(&config).unwrap();
    let outbox = Outbox::new(Spool::open(&cfg.state_dir.join("spool"), "boot-t").unwrap());
    let ctx = Ctx {
        exe: env!("CARGO_BIN_EXE_factory-daemon").into(),
        outbox: outbox.clone(),
        ledger: Ledger::open(&cfg.state_dir).unwrap(),
        creds: Creds::new(outbox.clone()),
        briefs: Arc::new(Desk::new(outbox.clone(), "boot-t")),
        runtimes: Runtimes::default(),
        live: std::sync::Mutex::default(),
        ending: std::sync::Mutex::default(),
        procs: Procs::default(),
        cfg,
    };
    let key = AttemptKey {
        job_id: "O7".into(),
        attempt: 1,
    };
    let accepted = Phase::Accepted {
        placed: Placed {
            worktree: d.join("work/O7/a1"),
            branch: "task/O7".into(),
            base_sha: "0a1b2c".into(),
        },
    };
    let rec = AttemptRecord {
        key: key.clone(),
        task_id: "O7".into(),
        repo: "r".into(),
        phase: accepted.clone(),
    };
    ctx.ledger.put(&rec).unwrap();
    for n in 0..40 {
        ctx.send(Body::Accept(Accept {
            job_id: format!("pad-{n}"),
            attempt: 1,
        }));
    }
    let spool = std::fs::read_dir(d.join("state/spool")).unwrap().next();
    let full = spool.unwrap().unwrap().metadata().unwrap().len();
    // With SIGXFSZ handled, a write past the limit fails with EFBIG instead
    // of ending the process.
    let _xfsz = signal(SignalKind::from_raw(25)).unwrap();
    let limited = std::process::Command::new("prlimit")
        .arg(format!("--pid={}", std::process::id()))
        .arg(format!("--fsize={full}:"))
        .status()
        .unwrap();
    assert!(limited.success(), "prlimit sets the file size limit");

    attempt::kill_orphan(&ctx, rec, Cause::CoreRestart, Duration::from_secs(20)).await;

    // No Death reached the spool, so the attempt has not ended: the next
    // Register names it running, and the core ends it again.
    assert_eq!(outbox.spool().after(&|_| 0).len(), 40);
    assert_eq!(ctx.ledger.get(&key).unwrap().unwrap().phase, accepted);
}
