//! The replay check on a store whose projection is missing or behind its log.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::model::*;
use fc_domain::payload::*;
use fc_domain::replay::{ReplayCheck, Replayed};
use fc_domain::*;
use fc_store::NewEvent;
use fc_testkit::{ReplayCheckError, TestDb, replay_check_store, test_db};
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

#[tokio::test]
async fn an_empty_store_is_not_checked() {
    let db = test_db().await;
    assert!(matches!(
        replay_check_store(&db.store().await).await,
        Ok(Replayed {
            folded_to: 0,
            check: ReplayCheck::NotChecked,
            ..
        })
    ));
}

#[tokio::test]
async fn a_log_without_a_projection_fails() {
    let (db, admin) = booted().await;
    admin.batch_execute("delete from projection").await.unwrap();
    let checked = replay_check_store(&db.store().await).await;
    assert!(
        matches!(checked, Err(ReplayCheckError::NoProjection)),
        "{checked:?}"
    );
}

#[tokio::test]
async fn a_projection_behind_the_log_fails_with_both_seqs() {
    let (db, admin) = booted().await;
    let log_seq = db
        .store()
        .await
        .load_events()
        .await
        .unwrap()
        .last()
        .unwrap()
        .seq;
    admin
        .batch_execute("update projection set seq = seq - 1")
        .await
        .unwrap();
    let checked = replay_check_store(&db.store().await).await;
    let Err(ReplayCheckError::ProjectionBehind {
        projection_seq,
        log_seq: reported,
    }) = checked
    else {
        panic!("a projection one event behind is reported, got {checked:?}")
    };
    assert_eq!((projection_seq, reported), (log_seq - 1, log_seq));
}
