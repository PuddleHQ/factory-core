//! The `factory-core` binary as its supervisor and its operator run it: the
//! token hash it prints, how it fails to start, and a boot on the HTTP
//! GitHub backend.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::EventBody;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn factory_core() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_factory-core"));
    command
        .env_remove(fc_core::kill::ENV)
        .env_remove("FC_CONFIG");
    command
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn token_hash_prints_the_hash_of_the_token_on_stdin() {
    let mut child = factory_core()
        .arg("token-hash")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"abc\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).as_ref()
        ),
        (
            Some(0),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n"
        )
    );
}

#[test]
fn token_hash_fails_on_a_stdin_that_is_not_text() {
    let mut child = factory_core()
        .arg("token-hash")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&[0xff, 0xfe])
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        (out.status.code(), out.stdout.len(), stderr(&out)),
        (
            Some(1),
            0,
            "factory-core: stream did not contain valid UTF-8\n".into()
        )
    );
}

#[test]
fn a_config_that_cannot_be_read_fails_the_start() {
    let out = factory_core()
        .args(["run", "--config", "/nonexistent/core.toml"])
        .output()
        .unwrap();
    assert_eq!(
        (out.status.code(), stderr(&out)),
        (
            Some(1),
            "factory-core: reading /nonexistent/core.toml: No such file or directory (os error 2)\n"
                .into()
        )
    );
}

fn write_config(dir: &Path, database_url: &str) -> std::path::PathBuf {
    let token = dir.join("gh.token");
    std::fs::write(&token, "gho_unused\n").unwrap();
    let config = dir.join("core.toml");
    std::fs::write(
        &config,
        format!(
            "listen = \"127.0.0.1:0\"\ndatabase_url = \"{database_url}\"\ntls_dir = \"{}\"\n\
             [github]\nbackend = \"http\"\n\
             [credentials]\nmode = \"dev\"\ntoken_file = \"{}\"\n",
            dir.join("tls").display(),
            token.display()
        ),
    )
    .unwrap();
    config
}

/// A point in the life of a job without the kind of the job is unknown too.
#[test]
fn an_unknown_kill_point_fails_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "postgres://unused");
    let points = "dispatch-before-commit assign-before-send assign-after-send accept-after-commit \
                  turn-after-commit result-before-commit result-before-ack kill-before-send";
    let of = |kind: &str| {
        let points: Vec<String> = points.split(' ').map(|p| format!("{kind}:{p}")).collect();
        points.join(", ")
    };
    let kinds = [
        "worker",
        "research",
        "review",
        "decision-drafter",
        "judge",
        "investigator",
    ];
    let [worker, research, review, drafter, judge, investigator] = kinds.map(of);
    for unknown in ["nowhere", "assign-before-send"] {
        let out = factory_core()
            .args(["run", "--config"])
            .arg(&config)
            .env(fc_core::kill::ENV, unknown)
            .output()
            .unwrap();
        assert_eq!(
            (out.status.code(), stderr(&out)),
            (
                Some(1),
                format!(
                    "factory-core: FC_KILL_AT={unknown} is not a kill point; known: \
                     {worker}, {research}, {review}, {drafter}, {judge}, {investigator}, \
                     pr-before-create, pr-after-create, arm-after-enable, \
                     status-before-post, status-after-post, queue-status-before-post, \
                     queue-status-after-post, close-before, close-after\n"
                )
            )
        );
    }
}

/// An empty `FC_KILL_AT` arms nothing.
#[tokio::test]
async fn the_core_boots_on_the_http_backend_and_says_where_it_listens() {
    let db = fc_testkit::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), &db.url);
    let mut child = factory_core()
        .env("FC_CONFIG", &config)
        .env(fc_core::kill::ENV, "")
        .arg("run")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let pid = child.id();
    let stdout = child.stdout.take().unwrap();
    let line = tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).map(|_| line)
    })
    .await
    .unwrap()
    .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let prefix = format!("factory-core {} listening on 127.0.0.1:", fc_core::VERSION);
    let port = line
        .strip_suffix('\n')
        .and_then(|l| l.strip_prefix(&prefix))
        .expect("the listening line");
    assert!(port.parse::<u16>().is_ok_and(|p| p != 0), "{line}");
    assert!(dir.path().join("tls/ca.pem").exists());
    let events = db.store().await.load_events().await.unwrap();
    let Some(EventBody::CoreBooted(booted)) = events.first().map(|e| &e.body) else {
        panic!("the first event is core.booted: {events:?}");
    };
    let (millis, booted_pid) = booted.boot_id.split_once('-').expect("<ms>-<pid>");
    let millis: i64 = millis.parse().unwrap();
    assert!(
        (booted.at.0 - 60_000..=booted.at.0).contains(&millis),
        "{booted:?}"
    );
    assert_eq!(
        (
            booted_pid,
            booted.core_version.as_str(),
            &booted.config,
            booted.rules_version
        ),
        (
            pid.to_string().as_str(),
            fc_core::VERSION,
            &fc_domain::model::CoreConfig::default(),
            fc_domain::RULES_VERSION
        )
    );
}

#[tokio::test]
async fn a_boot_behind_the_open_pass_of_another_core_says_that_it_waits() {
    let db = fc_testkit::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), &db.url);
    let (mut other, connection) = tokio_postgres::connect(&db.url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    let pass = other.transaction().await.unwrap();
    pass.batch_execute("lock table events in exclusive mode")
        .await
        .unwrap();

    let mut child = factory_core()
        .args(["run", "--config"])
        .arg(&config)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(child.stderr.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let first = tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        said.read_line(&mut line).map(|_| (said, line))
    });
    let (said, waits) = first.await.unwrap().unwrap();
    pass.rollback().await.unwrap();
    let listening = tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        stdout.read_line(&mut line).map(|_| line)
    });
    let listening = listening.await.unwrap().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    drop(said);

    assert_eq!(
        waits,
        "factory-core: the boot waits until another core's open pass ends\n"
    );
    assert!(listening.contains(" listening on "), "{listening}");
}
