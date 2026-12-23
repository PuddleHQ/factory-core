//! The check of a stored projection against the state its log rebuilds.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::fold;
use fc_domain::*;
use fc_store::NewEvent;
use fc_testkit::{ProjectionError, TestDb, check_projection, test_db};
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_000);

/// A store with one boot recorded, and an admin connection to its database.
async fn booted() -> (TestDb, tokio_postgres::Client) {
    let db = test_db().await;
    let mut store = db.store().await;
    let booted = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: CoreConfig::default(),
        rules_version: RULES_VERSION,
    });
    store
        .submit(
            &mut State::default(),
            T0,
            NewEvent::new(Actor::Core, booted),
        )
        .await
        .unwrap();
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    (db, client)
}

async fn check(db: &TestDb) -> Result<(), ProjectionError> {
    let mut store = db.store().await;
    let snapshot = store.snapshot().await.unwrap();
    let events = snapshot.load_events_to(u64::MAX).await.unwrap();
    let projection = snapshot.load_projection().await.unwrap();
    check_projection(projection, &events, &fold(&events))
}

#[tokio::test]
async fn an_empty_store_needs_no_projection() {
    let checked = check(&test_db().await).await;
    assert!(matches!(checked, Ok(())), "{checked:?}");
}

#[tokio::test]
async fn a_log_without_a_projection_fails() {
    let (db, admin) = booted().await;
    admin.batch_execute("delete from projection").await.unwrap();
    let checked = check(&db).await;
    assert!(
        matches!(checked, Err(ProjectionError::Missing)),
        "{checked:?}"
    );
}

#[tokio::test]
async fn a_projection_behind_the_log_fails_with_both_seqs() {
    let (db, admin) = booted().await;
    admin
        .batch_execute("update projection set seq = seq - 1")
        .await
        .unwrap();
    let checked = check(&db).await;
    assert!(
        matches!(
            checked,
            Err(ProjectionError::Behind {
                projection_seq: 0,
                log_seq: 1
            })
        ),
        "{checked:?}"
    );
}

#[tokio::test]
async fn a_projection_that_is_not_the_fold_of_the_log_fails() {
    let (db, admin) = booted().await;
    assert!(matches!(check(&db).await, Ok(())));
    admin
        .batch_execute("update projection set data = jsonb_set(data, '{tick_no}', '99')")
        .await
        .unwrap();
    let checked = check(&db).await;
    assert!(
        matches!(&checked, Err(ProjectionError::Differs { stored, rebuilt })
            if (stored.tick_no, rebuilt.tick_no) == (99, 0)),
        "{checked:?}"
    );
}
