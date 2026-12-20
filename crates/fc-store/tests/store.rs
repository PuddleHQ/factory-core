//! The event store against a real Postgres: append in one transaction,
//! gap-free sequence numbers, idempotency keys, the projection, rebuild.

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::state::STATE_VERSION;
use fc_domain::*;
use fc_store::{Appended, NewEvent, Store, StoreError, append};
use fc_testkit::{TestDb, test_db};
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_123);

fn boot() -> NewEvent {
    NewEvent::new(
        Actor::Core,
        EventBody::CoreBooted(CoreBooted {
            core_version: "0.1.0".into(),
            boot_id: "boot-1".into(),
            at: T0,
            config: CoreConfig::default(),
        }),
    )
}

fn repo_add(repo: &str) -> NewEvent {
    NewEvent::new(
        Actor::Driver,
        EventBody::RepoEnrolled(RepoEnrolled {
            repo: repo.into(),
            integration_branch: "main".into(),
            installation_id: None,
            spec_paths: vec![],
            own: true,
        }),
    )
}

/// A booted store with one enrolled repo: events 1 (boot), 2 (tick), 3 (repo).
async fn started(db: &TestDb) -> (Store, State) {
    let mut store = db.store().await;
    let mut state = State::default();
    store.submit(&mut state, T0, boot()).await.unwrap();
    store
        .submit(&mut state, T0, repo_add("acme/widgets").with_key("cmd-1"))
        .await
        .unwrap();
    (store, state)
}

async fn raw(db: &TestDb) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

#[tokio::test]
async fn an_input_is_stored_with_its_tick_under_gap_free_sequence_numbers() {
    let db = test_db().await;
    let (store, _) = started(&db).await;

    let events = store.load_events().await.unwrap();

    assert_eq!(
        events,
        vec![
            Event {
                seq: 1,
                recorded_at: T0,
                actor: Actor::Core,
                idem_key: None,
                body: boot().body
            },
            Event {
                seq: 2,
                recorded_at: T0,
                actor: Actor::Core,
                idem_key: None,
                body: EventBody::TickClock(TickClock {
                    tick_no: 1,
                    now: T0,
                    trigger: TickTrigger::Input,
                }),
            },
            Event {
                seq: 3,
                recorded_at: T0,
                actor: Actor::Driver,
                idem_key: Some("cmd-1".into()),
                body: repo_add("acme/widgets").body,
            },
        ]
    );
}

#[tokio::test]
async fn a_duplicate_idempotency_key_returns_the_first_result_and_appends_nothing() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let before = state.clone();
    let later = Timestamp(T0.0 + 5_000);

    let retried = store
        .submit(
            &mut state,
            later,
            repo_add("acme/widgets").with_key("cmd-1"),
        )
        .await;

    let first = Event {
        seq: 3,
        recorded_at: T0,
        actor: Actor::Driver,
        idem_key: Some("cmd-1".into()),
        body: repo_add("acme/widgets").body,
    };
    assert_eq!(retried.unwrap(), Appended::Duplicate(vec![first]));
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(state, before);
}

#[tokio::test]
async fn a_duplicate_returns_the_decisions_the_first_input_caused() {
    let db = test_db().await;
    let mut store = db.store().await;
    let mut state = State::default();
    let mut on_subscription = boot();
    if let EventBody::CoreBooted(booted) = &mut on_subscription.body {
        let choice = RuntimeChoice {
            runtime: "claude-cli".into(),
            model: "sonnet".into(),
            pool: Some("subscription:acct".into()),
        };
        booted.config.tiers = [(Tier::Standard, vec![choice])].into();
    }
    // A pool with no sample is stale, which raises an alert: one decision.
    let first = store
        .submit(&mut state, T0, on_subscription.clone().with_key("boot-1"))
        .await;

    let retried = store
        .submit(&mut state, T0, on_subscription.with_key("boot-1"))
        .await;

    let first = first.unwrap();
    let types: Vec<&str> = first.events().iter().map(|e| e.body.type_name()).collect();
    assert_eq!(types, ["core.booted", "alert.raised"]);
    assert_eq!(
        retried.unwrap(),
        Appended::Duplicate(first.events().to_vec())
    );
    assert_eq!(store.load_events().await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_projection_is_the_state_at_the_end_of_the_log() {
    let db = test_db().await;
    let (store, state) = started(&db).await;

    let projection = store.load_projection().await.unwrap();
    let rebuilt = store.rebuild().await.unwrap();

    assert_eq!(state.last_seq, 3);
    assert_eq!(projection, Some((3, state.clone())));
    assert_eq!(rebuilt, state);
    assert_eq!(
        state.repos.keys().collect::<Vec<_>>(),
        [&RepoName::from("acme/widgets")]
    );
}

#[tokio::test]
async fn a_missing_or_outdated_projection_is_rebuilt_from_the_events() {
    let db = test_db().await;
    let (store, state) = started(&db).await;
    let sql = raw(&db).await;

    sql.execute("update projection set seq = 2", &[])
        .await
        .unwrap();
    let behind = store.load_state().await.unwrap();
    sql.execute("delete from projection", &[]).await.unwrap();
    let missing = store.load_state().await.unwrap();

    assert_eq!(behind, state);
    assert_eq!(missing, state);
}

#[tokio::test]
async fn a_projection_of_another_state_version_is_not_read() {
    let db = test_db().await;
    let (store, state) = started(&db).await;
    let sql = raw(&db).await;
    let stale_name = format!("state@{}", STATE_VERSION + 1);

    sql.execute(
        "update projection set name = $1, data = '{}'",
        &[&stale_name],
    )
    .await
    .unwrap();

    assert_eq!(store.load_projection().await.unwrap(), None);
    assert_eq!(store.load_state().await.unwrap(), state);
}

#[tokio::test]
async fn events_can_be_neither_updated_nor_deleted() {
    let db = test_db().await;
    let (store, _) = started(&db).await;
    let sql = raw(&db).await;

    let update = sql
        .execute("update events set actor = 'user' where seq = 3", &[])
        .await;
    let delete = sql.execute("delete from events where seq = 3", &[]).await;

    let message = |result: Result<u64, tokio_postgres::Error>| {
        result
            .unwrap_err()
            .as_db_error()
            .map(|e| e.message().to_owned())
    };
    let refused = Some("events is append-only: rows are never updated or deleted".to_owned());
    assert_eq!(message(update), refused);
    assert_eq!(message(delete), refused);
    assert_eq!(store.load_events().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_state_that_is_not_the_fold_of_the_log_is_refused() {
    let db = test_db().await;
    let (mut store, _) = started(&db).await;
    let mut stale = State::default();

    let error = store
        .submit(&mut stale, T0, repo_add("acme/other"))
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "the log ends at 3 and the state expects 0: \
         the state is not the fold of this log, or another writer appended"
    );
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(stale, State::default());
}

#[tokio::test]
async fn an_append_that_is_not_committed_leaves_no_trace() {
    let db = test_db().await;
    let (store, state) = started(&db).await;
    let mut sql = raw(&db).await;
    let input = repo_add("acme/other");
    let mut next = state.clone();
    let decisions = step(&mut next, &input.body);

    let tx = sql.transaction().await.unwrap();
    let appended = append(&tx, T0, &input, &decisions, &next).await.unwrap();
    tx.rollback().await.unwrap();

    assert_eq!(
        appended.events().iter().map(|e| e.seq).collect::<Vec<_>>(),
        [4]
    );
    assert_eq!(store.load_events().await.unwrap().len(), 3);
    assert_eq!(store.load_projection().await.unwrap(), Some((3, state)));
}

#[tokio::test]
async fn a_decision_is_not_accepted_as_an_input() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let decision = EventBody::JobFinished(JobFinished {
        job_id: JobId(9),
        outcome: JobOutcome::Succeeded,
    });

    let error = store
        .submit(&mut state, T0, NewEvent::new(Actor::Core, decision))
        .await;

    assert!(matches!(error, Err(StoreError::NotAnInput("job.finished"))));
    assert_eq!(state.last_seq, 3);
}

#[tokio::test]
async fn migrating_twice_changes_nothing() {
    let db = test_db().await;
    let (mut store, state) = started(&db).await;

    store.migrate().await.unwrap();

    assert_eq!(store.load_state().await.unwrap(), state);
}

#[tokio::test]
async fn a_periodic_tick_is_recorded_as_its_own_input() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let later = Timestamp(T0.0 + 15_000);

    let events = store.tick(&mut state, later).await.unwrap();

    assert_eq!(
        events,
        vec![Event {
            seq: 4,
            recorded_at: later,
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::TickClock(TickClock {
                tick_no: 2,
                now: later,
                trigger: TickTrigger::Periodic,
            }),
        }]
    );
    assert_eq!(state.now, later);
}

#[tokio::test]
async fn a_recorded_key_is_found_with_its_decisions_and_an_unknown_key_is_not() {
    let db = test_db().await;
    let (store, _) = started(&db).await;

    let found = store.find_key("cmd-1").await.unwrap().unwrap();

    assert_eq!(
        found.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [3],
        "repo.enrolled decides nothing"
    );
    assert_eq!(store.find_key("cmd-2").await.unwrap(), None);
}

#[tokio::test]
async fn the_last_number_of_a_key_series_is_its_highest_recorded_seq() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    for (n, key) in [
        "h1/boot-a/1",
        "h1/boot-a/2",
        "h1/boot-a/10",
        "h1/boot-b/40",
        "h1/boot-a/x",
    ]
    .into_iter()
    .enumerate()
    {
        let input = repo_add(&format!("acme/r{n}")).with_key(key);
        store.submit(&mut state, T0, input).await.unwrap();
    }

    assert_eq!(store.last_key_number("h1/boot-a/").await.unwrap(), 10);
    assert_eq!(store.last_key_number("h1/boot-b/").await.unwrap(), 40);
    assert_eq!(store.last_key_number("h2/boot-a/").await.unwrap(), 0);
}

#[tokio::test]
async fn the_before_commit_hook_sees_the_events_of_the_pass() {
    let db = test_db().await;
    let (mut store, mut state) = started(&db).await;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    store.on_before_commit(Box::new(move |events| {
        log.lock()
            .unwrap()
            .extend(events.iter().map(|e| e.body.type_name()));
    }));

    store
        .submit(&mut state, T0, repo_add("acme/gadgets"))
        .await
        .unwrap();

    assert_eq!(*seen.lock().unwrap(), ["tick.clock", "repo.enrolled"]);
}
