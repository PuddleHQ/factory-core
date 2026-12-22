//! Idempotency keys: the first result of a key stops at the next input, and
//! `append` itself answers a recorded key with that first result.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::payload::*;
use fc_domain::*;
use fc_store::{Appended, NewEvent, Store, append};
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
            config: model::CoreConfig::default(),
            rules_version: RULES_VERSION,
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

/// Events 1 (boot), 2 (tick), 3 (repo, key `cmd-1`), 4 (tick), 5 (repo).
async fn two_commands(db: &TestDb) -> (Store, State) {
    let mut store = db.store().await;
    let mut state = State::default();
    store.submit(&mut state, T0, boot()).await.unwrap();
    store
        .submit(&mut state, T0, repo_add("acme/widgets").with_key("cmd-1"))
        .await
        .unwrap();
    store
        .submit(&mut state, T0, repo_add("acme/gadgets"))
        .await
        .unwrap();
    (store, state)
}

fn first_command() -> Event {
    Event {
        seq: 3,
        recorded_at: T0,
        actor: Actor::Driver,
        idem_key: Some("cmd-1".into()),
        body: repo_add("acme/widgets").body,
    }
}

#[tokio::test]
async fn the_first_result_of_a_key_ends_at_the_next_input() {
    let db = test_db().await;
    let (store, _) = two_commands(&db).await;

    let found = store.find_key("cmd-1").await.unwrap();

    assert_eq!(found, Some(vec![first_command()]));
}

#[tokio::test]
async fn append_answers_a_recorded_key_with_its_first_result() {
    let db = test_db().await;
    let (store, state) = two_commands(&db).await;
    let (mut sql, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let retried = repo_add("acme/widgets").with_key("cmd-1");
    let mut next = state.clone();
    let decisions = step(&mut next, &retried.body).unwrap();

    let tx = sql.transaction().await.unwrap();
    let appended = append(&tx, T0, &retried, &decisions, &next).await.unwrap();
    tx.commit().await.unwrap();

    assert_eq!(appended, Appended::Duplicate(vec![first_command()]));
    assert_eq!(store.load_events().await.unwrap().len(), 5);
}
