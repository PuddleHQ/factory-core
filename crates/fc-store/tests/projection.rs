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
