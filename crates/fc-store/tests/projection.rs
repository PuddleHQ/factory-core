//! The projection row of this code's state version is the one a start reads.

use fc_domain::payload::*;
use fc_domain::state::STATE_VERSION;
use fc_domain::*;
use fc_store::NewEvent;
use fc_testkit::test_db;
use tokio_postgres::NoTls;

const T0: Timestamp = Timestamp(1_797_000_000_123);

#[tokio::test]
async fn a_start_reads_the_projection_stored_under_this_state_version() {
    let db = test_db().await;
    let mut store = db.store().await;
    let mut state = State::default();
    let boot = EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: "boot-1".into(),
        at: T0,
        config: model::CoreConfig::default(),
    });
    store
        .submit(&mut state, T0, NewEvent::new(Actor::Core, boot))
        .await
        .unwrap();
    let (sql, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let mut marked = state.clone();
    marked.tick_no = 99;

    sql.execute(
        "update projection set data = $2 where name = $1",
        &[
            &format!("state@{STATE_VERSION}"),
            &serde_json::to_value(&marked).unwrap(),
        ],
    )
    .await
    .unwrap();

    assert_eq!(store.load_state().await.unwrap(), marked);
}
