//! The projection row of this code's state version is the one a start
//! reads, and the schema version a release recorded is not migrated again.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::payload::*;
use fc_domain::state::STATE_VERSION;
use fc_domain::*;
use fc_store::NewEvent;
use fc_store::Store;
use fc_testkit::{TestDb, test_db};
use tokio_postgres::{Client, NoTls};

const T0: Timestamp = Timestamp(1_797_000_000_123);

/// A booted store, its state, a raw connection, and that state marked with
/// a tick number no fold of the log gives.
async fn booted(db: &TestDb) -> (Store, State, Client, State) {
    let mut store = db.store().await;
    let mut state = State::default();
    let boot = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: model::CoreConfig::default(),
        rules_version: RULES_VERSION,
    });
    store
        .submit(&mut state, T0, NewEvent::new(Actor::Core, boot))
        .await
        .unwrap();
    let (sql, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let mut marked = state.clone();
    marked.tick_no = 99;
    (store, state, sql, marked)
}

async fn store_projection(sql: &Client, seq: i64, state: &State) {
    sql.execute(
        "update projection set seq = $2, data = $3 where name = $1",
        &[
            &format!("state@{STATE_VERSION}"),
            &seq,
            &serde_json::to_value(state).unwrap(),
        ],
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_start_reads_the_projection_stored_under_this_state_version() {
    let db = test_db().await;
    let (mut store, _, sql, marked) = booted(&db).await;

    store_projection(&sql, 1, &marked).await;

    assert_eq!(store.load_state().await.unwrap(), marked);
}

#[tokio::test]
async fn a_projection_behind_the_log_is_not_read() {
    let db = test_db().await;
    let (mut store, state, sql, marked) = booted(&db).await;

    store_projection(&sql, 0, &marked).await;

    assert_eq!(store.load_state().await.unwrap(), state);
}

/// F8-J12. Each version has a row of its own, and any version can start next.
#[tokio::test]
async fn after_the_stored_states_are_deleted_a_start_folds_the_log() {
    let db = test_db().await;
    let (mut store, state, sql, marked) = booted(&db).await;
    let last = i64::try_from(state.last_seq).unwrap();
    store_projection(&sql, last, &marked).await;
    sql.batch_execute("insert into projection values ('state@1', 0, '{}')")
        .await
        .unwrap();
    let log = store.load_events().await.unwrap();

    let (mut deleted, end) = store.forget_projections().await.unwrap();

    deleted.sort();
    let of_this_version = (format!("state@{STATE_VERSION}"), state.last_seq);
    let expected = [("state@1".to_owned(), 0), of_this_version];
    assert_eq!((deleted.as_slice(), end), (&expected[..], state.last_seq));
    assert_eq!(store.load_state().await.unwrap(), state);
    assert_eq!(store.load_events().await.unwrap(), log);
    let again = store.forget_projections().await.unwrap();
    assert_eq!(again, (vec![], state.last_seq));
}

#[tokio::test]
async fn a_schema_that_a_newer_version_made_is_refused_and_not_changed() {
    let db = test_db().await;
    let (_, _, client, _) = booted(&db).await;
    client
        .batch_execute(
            "delete from schema_migrations; insert into schema_migrations (version) values (7)",
        )
        .await
        .unwrap();

    let refused = db.store().await.migrate().await.unwrap_err();

    assert_eq!(
        refused.to_string(),
        "the database has schema 7, and this version knows schema 1 at most: \
         run the version that made it, or a newer one"
    );
    let versions = "select version from schema_migrations";
    let versions = client.query(versions, &[]).await.unwrap();
    let versions: Vec<i32> = versions.iter().map(|row| row.get(0)).collect();
    assert_eq!(versions, [7], "version 1 is missing, and is not applied");
}

#[tokio::test]
async fn a_database_at_the_released_schema_version_is_not_migrated_again() {
    let db = test_db().await;
    let (mut store, _, sql, _) = booted(&db).await;

    sql.batch_execute(
        "delete from schema_migrations; insert into schema_migrations (version) values (1)",
    )
    .await
    .unwrap();

    store.migrate().await.unwrap();
}
