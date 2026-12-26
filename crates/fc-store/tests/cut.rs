//! The connection of a core breaks, at every request in turn.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::CoreConfig;
use fc_domain::payload::{CoreBooted, RepoEnrolled};
use fc_domain::{Actor, EventBody, RULES_VERSION, State, Timestamp};
use fc_store::{NewEvent, Store, StoreError};
use fc_testkit::{Cut, Lost, check_projection, test_db};
use std::time::{Duration, Instant};
use tokio_postgres::NoTls;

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
        let deadline = Instant::now() + Duration::from_secs(60);
        let next = loop {
            match life(&db.url).await {
                Err(StoreError::AnotherCore { .. }) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                next => break next,
            }
        };
        assert_eq!(next.unwrap(), 1, "{at}");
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

#[test]
fn a_core_waits_2_min_for_an_answer_as_long_as_a_clock_gap() {
    assert_eq!(fc_store::ANSWER_WITHIN, Duration::from_secs(120));
}
