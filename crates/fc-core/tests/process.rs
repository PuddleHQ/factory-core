//! The `factory-core` binary as its supervisor and its operator run it: the
//! token hash it prints, how it fails to start, and a boot on the HTTP
//! GitHub backend.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::EventBody;
use fc_domain::payload::RepoEnrolled;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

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

/// F8-J16: no wait ends these, so a supervisor sees them.
#[tokio::test]
async fn a_database_that_refuses_the_core_for_good_fails_the_start() {
    let db = fc_testkit::test_db().await;
    let (server, name) = db.url.rsplit_once('/').unwrap();
    let (user, host) = server.rsplit_once('@').unwrap();
    let user = user.rsplit_once(':').unwrap().0;
    let refused = [
        (
            format!("{user}:wrong@{host}/{name}"),
            "postgres: db error: FATAL: password authentication failed for user \"postgres\"",
        ),
        (
            format!("{server}/not_there"),
            "postgres: db error: FATAL: database \"not_there\" does not exist",
        ),
        (
            "postgresql+asyncpg://factory:HUNTER2@localhost/factory?sslmode=disable".to_owned(),
            "the database URL does not parse (not shown, it can hold the password)",
        ),
        (
            "postgresql:///factory".to_owned(),
            "the database URL names no host",
        ),
    ];
    for (url, why) in refused {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(dir.path(), &url);
        let mut run = tokio::process::Command::from(factory_core());
        run.args(["run", "--config"])
            .arg(&config)
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(30), run.output()).await;
        let out = out.expect("the core ends and does not wait").unwrap();
        assert_eq!(
            (out.status.code(), stderr(&out)),
            (Some(1), format!("factory-core: {why}\n"))
        );
    }
}

/// The previous binary, started again after a newer one has migrated.
#[tokio::test]
async fn a_schema_of_a_newer_version_fails_the_start_and_nothing_is_recorded() {
    let db = fc_testkit::test_db().await;
    let (client, connection) = tokio_postgres::connect(&db.url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
        .batch_execute("insert into schema_migrations (version) values (2)")
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), &db.url);

    let run = tokio::process::Command::from({
        let mut command = factory_core();
        command.args(["run", "--config"]).arg(&config);
        command
    })
    .kill_on_drop(true)
    .output();
    // A core that goes on would serve for ever.
    let out = tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        (out.status.code(), stderr(&out)),
        (
            Some(1),
            "factory-core: the database has schema 2, and this version knows schema 1 at most: \
             run the version that made it, or a newer one\n"
                .into()
        )
    );
    assert_eq!(db.store().await.load_events().await.unwrap(), []);
}

/// The error of `toml` shows the whole line.
#[test]
fn a_config_that_does_not_parse_fails_the_start_without_showing_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("core.toml");
    let text = "listen = \"127.0.0.1:0\"\ndatabase_url = \"postgres://factory:HUNTER2@h/db\n";
    std::fs::write(&config, text).unwrap();
    let out = factory_core()
        .args(["run", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert_eq!(
        (out.status.code(), stderr(&out)),
        (
            Some(1),
            format!(
                "factory-core: parsing {}: line 2: invalid basic string, expected `\"`\n",
                config.display()
            )
        )
    );
}

/// A `kill` of the process that `core.pid` names. The core would go on alone, and
/// the next start would make a second one beside it.
#[test]
fn the_keep_of_a_live_instance_takes_what_it_runs_along() {
    let dir = tempfile::tempdir().unwrap();
    let kept = dir.path().join("kept.pid");
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/dev-live.sh");
    let mut keep = Command::new(script)
        .args([
            "keep",
            "sh",
            "-c",
            "echo $$ >\"$0.new\"; mv \"$0.new\" \"$0\"; exec sleep 600",
        ])
        .arg(&kept)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !kept.exists() {
        assert!(Instant::now() < deadline, "`keep` starts its command");
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = std::fs::read_to_string(&kept).unwrap();
    let runs = Path::new("/proc").join(pid.trim());
    assert!(runs.exists());

    let sent = Command::new("kill").arg(keep.id().to_string()).status();
    assert!(sent.unwrap().success());

    assert_eq!(keep.wait().unwrap().code(), Some(143));
    assert!(!runs.exists());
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
        "fixer",
        "research",
        "review",
        "decision-drafter",
        "judge",
        "investigator",
        "red-investigator",
    ];
    let of_jobs = kinds.map(of).join(", ");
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
                     {of_jobs}, pr-before-create, pr-after-create, arm-after-enable, \
                     status-before-post, status-after-post, queue-status-before-post, \
                     queue-status-after-post, close-before, close-after, \
                     crash-loop-before-rename\n"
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

/// As a migration that alters a table does while `pg_dump` runs.
#[tokio::test]
async fn a_boot_whose_migration_waits_for_a_lock_says_so() {
    const MIGRATION_LOCK: i64 = 0x0066_635f_6d69_6772;
    let db = fc_testkit::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), &db.url);
    let (other, connection) = tokio_postgres::connect(&db.url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    let lock = "select pg_advisory_lock($1)";
    other.execute(lock, &[&MIGRATION_LOCK]).await.unwrap();

    let mut child = factory_core()
        .args(["run", "--config"])
        .arg(&config)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(child.stderr.take().unwrap()).lines();
    let listening = BufReader::new(child.stdout.take().unwrap());
    let first_line = tokio::task::spawn_blocking(move || (said.next().unwrap().unwrap(), said));
    // The core writes more lines, so the pipe stays open.
    let (waits, _said) = first_line.await.unwrap();
    let unlock = "select pg_advisory_unlock($1)";
    other.execute(unlock, &[&MIGRATION_LOCK]).await.unwrap();
    let first_line = tokio::task::spawn_blocking(|| listening.lines().next().unwrap().unwrap());
    let listening = first_line.await.unwrap();
    child.kill().unwrap();
    child.wait().unwrap();

    assert_eq!(
        waits,
        "factory-core: the boot waits in the migration of the schema: a dump or another core can \
         hold a lock"
    );
    assert!(listening.contains(" listening on "), "{listening}");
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

/// A person reads it before a fault, and not in the middle of one.
#[tokio::test]
async fn the_boot_says_that_a_new_bug_has_no_place_and_what_changes_that() {
    let db = fc_testkit::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), &db.url);
    let said = |config: &Path| {
        let mut child = factory_core()
            .args(["run", "--config"])
            .arg(config)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let stderr = child.stderr.take().unwrap();
        tokio::task::spawn_blocking(move || {
            let mut listening = String::new();
            stdout.read_line(&mut listening).unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(listening.contains(" listening on "), "{listening}");
            let lines = BufReader::new(stderr).lines().map(Result::unwrap);
            lines
                .filter(|line| line.contains("surgery"))
                .collect::<Vec<_>>()
        })
    };

    let unset = said(&config).await.unwrap();
    let rest = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("factory_repo = \"acme/factory\"\n{rest}")).unwrap();
    let not_enrolled = said(&config).await.unwrap();
    db.append(&[EventBody::RepoEnrolled(RepoEnrolled {
        repo: "acme/factory".into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    })])
    .await;
    let enrolled = said(&config).await.unwrap();

    assert_eq!(
        unset,
        [
            "factory-core: no surgery that needs a new bug can be opened: core.toml does not say which repository is \
          the one of factory-core, and a surgery files a bug there. Put this line above the first \
          [section] of core.toml, and start the core again: factory_repo = '<owner>/<repo>'"
        ]
    );
    assert_eq!(
        not_enrolled,
        [
            "factory-core: no surgery that needs a new bug can be opened: acme/factory is the factory_repo of \
          core.toml and is not enrolled, and a surgery files a bug there. Enrol it: core repo add \
          acme/factory --integration-branch <branch>, or correct the name in core.toml and \
             start the core again"
        ]
    );
    assert_eq!(enrolled, [""; 0]);
}
