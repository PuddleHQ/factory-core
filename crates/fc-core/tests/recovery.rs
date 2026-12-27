//! Flow 8 with a real `factory-core` process: an outage of a Postgres that the
//! test stops and starts again, and a suspended core. The test is the
//! supervisor: it starts the core again when the core has ended.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

mod common;

use common::daemon::StubDaemon;
use common::*;
use fc_core::boot::{connect, load, retry_after};
use fc_domain::model::Cause;
use fc_domain::{Event, EventBody, State};
use fc_testkit::{Cut, Lost, TestServer};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

async fn wait_for(what: &str, h: &Harness, mut done: impl AsyncFnMut(&Harness) -> bool) {
    assert!(
        holds(HANG, async || done(h).await).await,
        "no {what}:\n{}",
        h.log()
    );
}

fn boots(events: &[Event]) -> usize {
    count(events, |b| matches!(b, EventBody::CoreBooted(_)))
}

/// A core with a task whose only run has begun and does not end by itself.
async fn with_a_running_attempt(db: fc_testkit::TestDb) -> (Harness, StubDaemon) {
    let mut h = Harness::on(db);
    h.start(None).await;
    h.cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    let out = h
        .cli(&["host", "add", "work-1", "--tags", "linux"])
        .await
        .unwrap();
    let token = out
        .lines()
        .find_map(|l| l.strip_prefix("token (shown once): "))
        .expect("host add prints the token");
    let daemon = StubDaemon::spawn(h.endpoint(), h.ca(), "work-1", token, h.fake.path().into());
    daemon.hold_runs(true);
    h.cli(&[
        "task",
        "add",
        "--repo",
        REPO,
        "--title",
        "add a health endpoint",
        "--maintenance",
        "--priority",
        "P2",
        "--footprint-files",
        "src/**",
        "--footprint-area",
        "core",
        "--tags",
        "linux",
    ])
    .await
    .unwrap();
    wait_for("turn of the run", &h, async |h| {
        types(&h.events().await).contains(&"runtime.turn")
    })
    .await;
    (h, daemon)
}

async fn wait_for_the_cleanup(h: &Harness) {
    wait_for("cleanup of the task", h, async |h| {
        types(&h.events().await).contains(&"cleanup.done")
    })
    .await;
}

/// F8-J2. The run ends while nobody can record it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_postgres_outage_costs_one_restart_and_the_result_of_the_run_is_applied_once() {
    let mut server = TestServer::start().await;
    let (mut h, daemon) = with_a_running_attempt(server.db().await).await;

    server.stop().await;
    h.wait_exit().await;
    let after_the_exit = h.log();
    daemon.hold_runs(false);
    let logged = h.spawn(None);
    let mut waiting = String::new();
    while waiting.lines().count() < 3 {
        assert!(!h.exited(), "the core waits:\n{}", h.log());
        tokio::time::sleep(Duration::from_millis(50)).await;
        waiting = h.log().split_off(logged);
    }
    server.start_again().await;
    h.wait_up(logged, None).await;
    wait_for_the_cleanup(&h).await;

    assert!(
        after_the_exit.contains("factory-core: the event store failed, stopping: postgres: "),
        "{after_the_exit}"
    );
    let waits: Vec<&str> = waiting
        .lines()
        .take(3)
        .map(|line| line.split_once(": postgres: ").unwrap().0)
        .collect();
    assert_eq!(
        waits,
        [
            "factory-core: the boot waits for Postgres, and tries again in 1 s",
            "factory-core: the boot waits for Postgres, and tries again in 2 s",
            "factory-core: the boot waits for Postgres, and tries again in 4 s",
        ]
    );
    let events = h.events().await;
    let of = |name: &str| types(&events).iter().filter(|t| **t == name).count();
    assert_eq!(
        (
            boots(&events),
            of("result.applied"),
            of("attempt.accepted"),
            of("pr.opened"),
            h.deaths
        ),
        (2, 1, 1, 1, 1),
        "{:?}",
        types(&events)
    );
    assert_eq!(daemon.starts().into_values().collect::<Vec<_>>(), [1]);
    h.stop().await;
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}

/// F8-J19. A second core on the database of a core that runs, as an orphan and
/// its restart are. The first one dies without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_core_waits_and_says_so_until_the_first_one_is_gone() {
    let db = fc_testkit::test_db().await;
    let (name, url) = (db.name.clone(), db.url.clone());
    let mut first = Harness::on(db);
    let mut second = Harness::on(fc_testkit::TestDb { name, url });
    first.start(None).await;

    let logged = second.spawn(None);
    wait_for("second try", &second, async |h| {
        h.log().lines().count() >= 2
    })
    .await;
    let waiting = second.log();
    let during = first.events().await;
    first
        .cli(&["repo", "add", REPO, "--integration-branch", "master"])
        .await
        .unwrap();
    first.stop().await;
    second.wait_up(logged, None).await;

    for (line, secs) in waiting.lines().zip([1, 2]) {
        let start = format!(
            "factory-core: the boot waits for Postgres, and tries again in {secs} s: \
             another core holds this database, with process "
        );
        assert!(line.starts_with(&start), "{line}");
    }
    assert_eq!((boots(&during), boots(&second.events().await)), (1, 2));
    second.stop().await;
    fc_testkit::assert_replays(&mut second.db.store().await).await;
}

/// F8-J19. The core ends at once, and not at its next pass, which would find
/// only that the connection is closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_whose_connection_ends_does_not_go_on_without_the_lock() {
    let mut h = Harness::on(fc_testkit::test_db().await);
    h.start(None).await;
    let (client, connection) = tokio_postgres::connect(&h.db.url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    let ended = client
        .execute(
            "select pg_terminate_backend(pid) from pg_locks
             where locktype = 'advisory' and granted
               and database = (select oid from pg_database where datname = current_database())",
            &[],
        )
        .await
        .unwrap();
    h.wait_exit().await;

    assert_eq!(ended, 1);
    let log = h.log();
    assert_eq!(
        log.lines().last(),
        Some(
            "factory-core: the event store failed, stopping: postgres: db error: \
             FATAL: terminating connection due to administrator command"
        ),
        "{log}"
    );
    h.start(None).await;
    assert_eq!(boots(&h.events().await), 2);
}

#[test]
fn the_waits_for_postgres_double_from_1_s_to_30_s_and_stay_there() {
    let waits = [0, 1, 2, 3, 4, 5, 6, 40, u32::MAX].map(|failed| retry_after(failed).as_secs());
    assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30, 30]);
}

/// On the paused clock, which goes on when nothing else can.
#[tokio::test(start_paused = true)]
async fn a_server_that_takes_the_connection_and_says_nothing_is_tried_again() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("postgresql://u@{}/db", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicU32::new(0));
    let seen = calls.clone();
    tokio::spawn(async move {
        let mut open = Vec::new();
        loop {
            open.push(listener.accept().await.unwrap());
            seen.fetch_add(1, Ordering::Relaxed);
        }
    });

    let waited = tokio::time::timeout(Duration::from_secs(3_600), connect(&url)).await;

    assert!(waited.is_err(), "it waits for as long as it takes");
    let calls = calls.load(Ordering::Relaxed);
    assert!((80..=100).contains(&calls), "{calls} tries in an hour");
}

/// F8-J25. A proxy hides from a boot that Postgres has lost its connection.
/// Returns what the boot gives, for each request at which that happens.
async fn boot_that_loses_its_connection_at(at: u32) -> (bool, usize) {
    let db = fc_testkit::test_db().await;
    let cut = Cut::new(&db.url, at, Lost::Unseen);
    let (store, state) = load(&cut.url).await.unwrap();
    assert_eq!(state, State::default(), "{at}");
    drop(store);
    (
        cut.happened(),
        db.store().await.load_events().await.unwrap().len(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_that_gets_no_answer_at_any_request_begins_again() {
    let mut boots = tokio::task::JoinSet::new();
    for at in 0..40 {
        boots.spawn(boot_that_loses_its_connection_at(at));
    }
    let ended = boots.join_all().await;

    assert!(ended.iter().all(|(_, events)| *events == 0));
    let happened = ended.iter().filter(|(happened, _)| *happened).count();
    assert!((10..40).contains(&happened), "{happened}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_that_begins_again_says_why_and_comes_up() {
    let db = fc_testkit::test_db().await;
    // The requests before this are of the connection and its lock.
    let cut = Cut::new(&db.url, 8, Lost::Unseen);
    let (name, url) = (db.name.clone(), cut.url.clone());
    let mut h = Harness::on(fc_testkit::TestDb { name, url });

    h.start(None).await;

    let log = h.log();
    let begins = "factory-core: the boot begins again in 1 s: no answer from Postgres to the \
                  migration can come any more: Postgres has ended its session\n";
    assert!(log.contains(begins), "{log}");
    assert_eq!((boots(&h.events().await), h.deaths), (1, 0));
}

/// F8-J3 as it happens: the machine sleeps for over 2 min and wakes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "suspends a core for longer than CLOCK_GAP, which is over the limit of a test"]
async fn a_core_that_was_suspended_restarts_and_its_run_dies_as_core_restart() {
    let signal = |h: &Harness, name: &str| {
        let kill = Command::new("kill")
            .args([name, &h.core_pid().to_string()])
            .status();
        assert!(kill.unwrap().success());
    };
    let (mut h, daemon) = with_a_running_attempt(fc_testkit::test_db().await).await;

    signal(&h, "-STOP");
    let before = h.events().await.len();
    // The length of the suspension is what the test is about.
    tokio::time::sleep(Duration::from_secs(125)).await;
    signal(&h, "-CONT");
    h.wait_exit().await;
    let recorded_in_the_gap = h.events().await.len() - before;
    let log = h.log();
    daemon.hold_runs(false);
    h.start(None).await;
    wait_for_the_cleanup(&h).await;

    assert!(
        log.contains("so the machine slept or the clock moved, stopping"),
        "{log}"
    );
    assert_eq!(recorded_in_the_gap, 0);
    let events = h.events().await;
    let mut causes = BTreeMap::new();
    for event in &events {
        if let EventBody::DeathClassified(death) = &event.body {
            causes.insert(death.at.attempt, (death.cause, death.counted));
        }
        assert_ne!(event.body.type_name(), "host.lost");
    }
    assert_eq!(boots(&events), 2);
    assert!(
        causes
            .values()
            .all(|death| *death == (Cause::CoreRestart, false)),
        "{causes:?}"
    );
}

fn forget_projection(folder: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_factory-core"))
        .args(["forget-projection", "--config"])
        .arg(folder.join("core.toml"))
        .env_remove("FC_CONFIG")
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(said).unwrap())
}

/// On the paused clock, which goes on when nothing else can.
#[tokio::test(start_paused = true)]
async fn forget_projection_waits_ten_seconds_for_a_server_that_says_nothing() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("postgresql://u@{}/db", listener.local_addr().unwrap());
    let began = tokio::time::Instant::now();

    let silent = fc_core::boot::forget_projection(&url).await.unwrap_err();

    assert_eq!(
        silent.to_string(),
        "nothing is deleted: Postgres gives no answer in 10 s"
    );
    assert_eq!(began.elapsed().as_secs(), 10);
}

#[test]
fn forget_projection_names_the_config_that_it_cannot_read() {
    let folder = tempfile::tempdir().unwrap();

    let (ok, said) = forget_projection(folder.path());

    let missing = folder.path().join("core.toml");
    assert!(!ok, "{said}");
    assert!(said.contains(missing.to_str().unwrap()), "{said}");
}

/// F8-J12. The damaged state decodes and stands at the end of the log, so a boot takes
/// it. The command after which it does not is refused while a core runs, which would
/// write its state back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_after_forget_projection_has_the_state_of_the_log() {
    let mut h = Harness::on(fc_testkit::test_db().await);
    h.start(None).await;
    let enrol = ["repo", "add", REPO, "--integration-branch", "master"];
    h.cli(&enrol).await.unwrap();
    let (ok, said) = forget_projection(h.dir.path());
    assert!(!ok, "{said}");
    let refused = "factory-core: nothing is deleted: another core holds this database, with \
                   process ";
    assert!(said.starts_with(refused), "{said}");
    h.stop().await;

    let (sql, connection) = tokio_postgres::connect(&h.db.url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    // Another version left its state, which it takes when it boots again.
    let damage = "update projection set data = jsonb_set(data, '{repos}', '{}');
         insert into projection select 'state@1', 1, data from projection";
    sql.batch_execute(damage).await.unwrap();
    let add = [
        "task",
        "add",
        "--repo",
        REPO,
        "--title",
        "x",
        "--priority",
        "P1",
    ];
    let add = [&add[..], &["--footprint-area", "api", "--maintenance"]].concat();
    h.start(None).await;
    let without = h.cli(&add).await.unwrap_err();
    h.stop().await;
    let log = h.events().await;
    let forgotten = forget_projection(h.dir.path());
    let again = forget_projection(h.dir.path());

    assert!(without.contains("not an enrolled repo"), "{without}");
    let at = log.last().unwrap().seq;
    let version = fc_domain::state::STATE_VERSION;
    let ends =
        format!("the log is as it was and ends at event {at}. The next boot folds all of it\n");
    let deleted = format!(
        "deleted state@1, the state at event 1\ndeleted state@{version}, the state at event {at}\n"
    );
    let folds = format!(
        "factory-core: first it folds the log of {at} events, as the next boot will. A long log \
         takes minutes\n"
    );
    let mut lines: Vec<&str> = forgotten.1.split_inclusive('\n').collect();
    lines.sort_unstable();
    assert_eq!(
        (forgotten.0, lines.concat()),
        (true, [&deleted, &folds, &ends].map(String::as_str).concat())
    );
    assert_eq!(again, (true, format!("no state was stored\n{ends}{folds}")));
    assert_eq!(h.events().await, log);
    h.start(None).await;
    let boot = format!("the boot folds the log of {at} events. A long log takes minutes\n");
    assert_eq!(h.log().matches(&boot).count(), 1, "{}", h.log());
    h.cli(&add).await.unwrap();
    let status = h.cli(&["status"]).await.unwrap();
    let boots: Vec<&str> = status.lines().filter(|l| l.starts_with("boot ")).collect();
    let is_first: Vec<bool> = boots
        .iter()
        .map(|l| l.ends_with(", the first one"))
        .collect();
    assert_eq!(is_first, [false, false, true], "{status}");
    h.stop().await;
    fc_testkit::assert_replays(&mut h.db.store().await).await;
}
