//! The connection of a core breaks, at every request in turn.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::CoreConfig;
use fc_domain::payload::{CoreBooted, RepoEnrolled};
use fc_domain::{Actor, EventBody, RULES_VERSION, State, Timestamp};
use fc_store::{DatabaseName, Failed, NewEvent, Server, Store, StoreError};
use fc_testkit::{Cut, Lost, check_projection, test_db};
use std::time::{Duration, Instant};
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Config, NoTls};

const T0: Timestamp = Timestamp(1_797_000_000_123);

/// A core from its first connection to its first passes, on an empty database.
/// Returns how often its command is in the log.
async fn life(url: &str) -> Result<usize, StoreError> {
    let mut store = Store::connect_as_core(url).await?;
    store.migrate().await?;
    let mut state = store.load_state().await?;
    let boot = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot".into(),
        at: T0,
        config: CoreConfig::default(),
        rules_version: RULES_VERSION,
    });
    let boot = NewEvent::new(Actor::Core, boot);
    store.submit(&mut state, T0, boot).await?;
    let command = EventBody::RepoEnrolled(RepoEnrolled {
        repo: "acme/widgets".into(),
        integration_branch: "main".into(),
        installation_id: None,
        spec_paths: vec![],
        own: true,
    });
    let command = NewEvent::new(Actor::Driver, command).with_key("cmd/1");
    store.submit(&mut state, T0, command.clone()).await?;
    // The client sends it again.
    store.submit(&mut state, T0, command).await?;
    store.tick(&mut state, Timestamp(T0.0 + 60_000)).await?;

    let snapshot = store.snapshot().await?;
    let events = snapshot.load_events_to(u64::MAX).await?;
    let stored = snapshot.load_projection().await?;
    drop(snapshot);
    assert_eq!(store.rebuild().await?, state);
    check_projection(stored, &events, &state).unwrap();
    assert!(events.iter().zip(1..).all(|(event, seq)| event.seq == seq));
    assert_eq!(store.last_key_number("cmd/").await?, 1);
    assert_eq!(store.find_key("cmd/1").await?.unwrap().len(), 1);
    let commands = events.iter().filter(|event| event.idem_key.is_some());
    Ok(commands.count())
}

/// The session of a core that has gone can last a moment, and holds the lock.
async fn no_core_is_left(client: &Client) {
    let others = "select count(*) from pg_stat_activity
                  where datname = current_database()
                    and backend_type = 'client backend' and pid <> pg_backend_pid()";
    let deadline = Instant::now() + Duration::from_secs(60);
    while client
        .query_one(others, &[])
        .await
        .unwrap()
        .get::<_, i64>(0)
        > 0
    {
        assert!(Instant::now() < deadline, "the session of a core is left");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A pass is there whole or not at all, and the core that starts next goes on
/// from what is there. Every second request, so that no test takes long on a busy
/// machine.
async fn every_second_request(lost: Lost, from: usize) {
    let db = test_db().await;
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    // For the time that this takes: no test here stops the server.
    let faster = format!("alter database {} set synchronous_commit = off", db.name);
    client.batch_execute(&faster).await.unwrap();
    for at in (from..).step_by(2) {
        let at = u32::try_from(at).unwrap();
        let empty = "drop schema public cascade; create schema public";
        client.batch_execute(empty).await.unwrap();
        let cut = Cut::new(&db.url, at, lost);

        let first = life(&cut.url).await;

        if !cut.happened() {
            assert_eq!(first.unwrap(), 1);
            assert!(at > 30, "{at}");
            return;
        }
        assert!(
            matches!(first, Err(StoreError::Postgres(_))),
            "{at}: {first:?}"
        );
        no_core_is_left(&client).await;
        assert_eq!(life(&db.url).await.unwrap(), 1, "{at}");
        no_core_is_left(&client).await;
    }
}

#[tokio::test]
async fn a_core_whose_connection_ends_before_any_request_leaves_a_whole_log() {
    tokio::join!(
        every_second_request(Lost::Request, 0),
        every_second_request(Lost::Request, 1)
    );
}

#[tokio::test]
async fn a_core_that_gets_no_answer_to_any_request_leaves_a_whole_log() {
    tokio::join!(
        every_second_request(Lost::Answer, 0),
        every_second_request(Lost::Answer, 1)
    );
}

/// Postgres loses the connection at the request that `call` makes, and this side
/// of it stays open. Returns the error of the call.
async fn unseen(
    call: impl AsyncFnOnce(&mut Store, &mut State) -> Result<(), StoreError>,
) -> String {
    let db = test_db().await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Unseen);
    let mut store = Store::connect_as_core(&cut.url).await.unwrap();
    store.migrate().await.unwrap();
    let mut state = store.load_state().await.unwrap();
    let mut store = store.with_answer_within(Duration::from_secs(1));
    cut.at_the_next();

    let error = call(&mut store, &mut state).await.unwrap_err().to_string();

    assert!(cut.happened());
    assert_eq!(state, State::default());
    assert_eq!(db.store().await.load_events().await.unwrap(), []);
    error
}

#[tokio::test]
async fn a_call_that_postgres_never_gets_ends_after_the_limit_and_is_named() {
    let tick = unseen(async |store, state| store.tick(state, T0).await.map(drop)).await;
    let enrol = || {
        let enrolled = EventBody::RepoEnrolled(RepoEnrolled {
            repo: "acme/widgets".into(),
            integration_branch: "main".into(),
            installation_id: None,
            spec_paths: vec![],
            own: true,
        });
        NewEvent::new(Actor::Driver, enrolled).with_key("cmd/1")
    };
    let input = unseen(async |store, state| store.submit(state, T0, enrol()).await.map(drop)).await;
    let command =
        unseen(async |store, state| store.command(state, T0, enrol()).await.map(drop)).await;
    let key = unseen(async |store, _| store.find_key("cmd/1").await.map(drop)).await;
    let last = unseen(async |store, _| store.last_key_number("cmd/").await.map(drop)).await;

    assert_eq!(
        [tick, input, command, key, last],
        [
            "no answer from Postgres to tick.clock in 1 s",
            "no answer from Postgres to repo.enrolled in 1 s",
            "no answer from Postgres to repo.enrolled in 1 s",
            "no answer from Postgres to the search for a key in 1 s",
            "no answer from Postgres to the search for the last key in 1 s",
        ]
    );
}

async fn client(config: &Config) -> Client {
    let (client, connection) = config.connect(NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

/// Reads the events under a watch, while another session has the lock that this
/// needs. That one gives the lock back after `meanwhile`.
async fn read_behind_a_lock(
    meanwhile: impl AsyncFnOnce(&Client, &str, &Cut),
) -> Result<(), StoreError> {
    let db = test_db().await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Request);
    let mut store = Store::connect(&cut.url).await.unwrap();
    store.migrate().await.unwrap();
    let watch = store.watch();
    let mut config: Config = db.url.parse().unwrap();
    let holder = client(&config).await;
    let other = client(config.dbname("postgres")).await;
    let lock = "begin; lock table events in access exclusive mode";
    holder.batch_execute(lock).await.unwrap();
    let read = async { store.load_events().await.map(drop) };
    let hold = async {
        meanwhile(&other, &db.name, &cut).await;
        holder.batch_execute("rollback").await.unwrap();
    };
    let watched = watch.over("the read of the events", read);
    tokio::join!(watched, hold).0
}

/// Until the watch has made four looks, so that three of them have ended. The clock
/// is paused, and the statement lets real time go by.
async fn some_looks(client: &Client, cut: &Cut) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let before = cut.connections();
    while cut.connections() < before + 4 {
        assert!(Instant::now() < deadline, "the watch looks no more");
        client.batch_execute("select 1").await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_that_waits_for_a_lock_goes_on_for_as_long_as_that_takes() {
    let ended = read_behind_a_lock(async |other, _, cut| some_looks(other, cut).await);
    ended.await.unwrap();
}

/// Whoever refuses a connection is there. It can have too many.
#[tokio::test(start_paused = true)]
async fn a_call_goes_on_while_postgres_refuses_new_connections() {
    let ended = read_behind_a_lock(async |other, name, cut| {
        let refuse = format!("alter database {name} allow_connections false");
        other.batch_execute(&refuse).await.unwrap();
        some_looks(other, cut).await;
    });
    ended.await.unwrap();
}

/// A proxy can hide from the call that Postgres is gone, and not from a look.
#[tokio::test(start_paused = true)]
async fn a_call_ends_when_postgres_takes_no_connection_for_two_minutes() {
    let db = test_db().await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Request);
    let watch = Store::connect(&cut.url).await.unwrap().watch();
    let start = tokio::time::Instant::now();
    cut.for_good();

    let never = std::future::pending::<Result<(), StoreError>>();
    let ended = watch.over("the call", never).await;

    assert_eq!(start.elapsed().as_secs(), 120);
    assert_eq!(
        ended.unwrap_err().to_string(),
        "no answer from Postgres to the call can come any more: Postgres has answered \
         no new connection for 120 s"
    );
}

/// The migration of a store that loses its connection unseen, under a watch.
#[tokio::test(start_paused = true)]
async fn a_call_ends_when_postgres_has_ended_its_session() {
    let db = test_db().await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Unseen);
    let mut store = Store::connect(&cut.url).await.unwrap();
    let watch = store.watch();
    cut.at_the_next();

    let ended = watch.over("the migration", store.migrate()).await;

    assert!(cut.happened());
    assert_eq!(
        ended.unwrap_err().to_string(),
        "no answer from Postgres to the migration can come any more: Postgres has ended its session"
    );
}

/// Postgres can have done it, so a restore must not say that it was refused.
#[tokio::test(start_paused = true)]
async fn a_database_whose_making_gets_no_answer_is_not_known_to_be_there() {
    let db = test_db().await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Unseen);
    let server = Server::connect(&cut.url).await.unwrap();
    cut.at_the_next();

    let ended = server.create(&DatabaseName::parse("new").unwrap()).await;

    let Err(Failed::Unknown(why)) = ended else {
        panic!("{ended:?}");
    };
    assert_eq!(
        why.to_string(),
        "no answer from Postgres to `create database` can come any more: Postgres has ended its \
         session"
    );
}

/// What a new connection puts right, and what it does not.
#[tokio::test]
async fn a_lost_connection_is_told_from_a_refused_statement() {
    let db = test_db().await;
    let config = db.url.parse().unwrap();
    let (one, other) = (client(&config).await, client(&config).await);
    let pid: i32 = one
        .query_one("select pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    let lost = |error| StoreError::Postgres(error).lost_the_connection();

    let refused = one.batch_execute("select 1 / 0").await.unwrap_err();
    let end = "select pg_terminate_backend($1)";
    let pid: [&(dyn ToSql + Sync); 1] = [&pid];
    let sleep = one.batch_execute("select pg_sleep(60)");
    let (ended, _) = tokio::join!(sleep, other.query_one(end, &pid));
    let closed = one.batch_execute("select 1").await.unwrap_err();

    assert_eq!(
        [lost(refused), lost(ended.unwrap_err()), lost(closed)],
        [false, true, true]
    );
    let (call, secs) = (String::new(), 1);
    assert!(StoreError::NoAnswer { call, secs }.lost_the_connection());
    assert!(!StoreError::NoHost.lost_the_connection());
}

#[test]
fn a_core_waits_2_min_for_an_answer_as_long_as_a_clock_gap() {
    assert_eq!(fc_store::ANSWER_WITHIN, Duration::from_secs(120));
}
