//! The projection row of this code's state version is the one a start
//! reads, and the schema version a release recorded is not migrated again.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::payload::*;
use fc_domain::state::STATE_VERSION;
use fc_domain::*;
use fc_store::{ForgetError, NewEvent, Store, StoreError};
use fc_testkit::{Cut, Lost, TestDb, test_db};
use std::time::{Duration, Instant};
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

const WAIT: Duration = Duration::from_secs(10);

/// The names and the places of the stored states.
async fn stored(sql: &Client) -> Vec<(String, i64)> {
    let rows = "select name, seq from projection order by name";
    let rows = sql.query(rows, &[]).await.unwrap();
    rows.iter().map(|row| (row.get(0), row.get(1))).collect()
}

fn of_this_version(state: &State) -> (String, i64) {
    let seq = i64::try_from(state.last_seq).unwrap();
    (format!("state@{STATE_VERSION}"), seq)
}

/// F8-J12. Each version has a row of its own, and any version can start next. A damaged
/// row can have any number.
#[tokio::test]
async fn after_the_stored_states_are_deleted_a_start_folds_the_log() {
    let db = test_db().await;
    let (mut store, state, sql, marked) = booted(&db).await;
    let of_this_version = of_this_version(&state);
    store_projection(&sql, of_this_version.1, &marked).await;
    sql.batch_execute("insert into projection values ('state@1', -4, '{}')")
        .await
        .unwrap();
    let log = store.load_events().await.unwrap();
    let (folds, mut folded) = tokio::sync::mpsc::unbounded_channel();
    store.on_fold(Box::new(move |events| folds.send(events).unwrap()));
    assert_eq!(store.load_state().await.unwrap(), marked);
    assert!(folded.try_recv().is_err(), "this start reads the state");

    let (mut deleted, end) = store.forget_projections(WAIT).await.unwrap();

    deleted.sort();
    let expected = [("state@1".to_owned(), -4), of_this_version];
    assert_eq!((deleted.as_slice(), end), (&expected[..], state.last_seq));
    assert_eq!(folded.try_recv(), Ok(state.last_seq));
    assert_eq!(store.load_state().await.unwrap(), state);
    assert_eq!(folded.try_recv(), Ok(state.last_seq));
    assert_eq!(store.load_events().await.unwrap(), log);
    let again = store.forget_projections(WAIT).await.unwrap();
    assert_eq!(again, (vec![], state.last_seq));
}

/// A new instance has nothing to fold, and says nothing of it.
#[tokio::test]
async fn an_empty_log_is_folded_without_a_word() {
    let db = test_db().await;
    let mut store = db.store().await;
    store.on_fold(Box::new(|events| panic!("{events} events")));

    let forgotten = store.forget_projections(WAIT).await.unwrap();

    assert_eq!(forgotten, (vec![], 0));
    assert_eq!(store.load_state().await.unwrap(), State::default());
}

/// The state can be the one thing that still lets a core start.
#[tokio::test]
async fn no_stored_state_is_deleted_where_no_core_could_start_without_it() {
    let faults = [
        (
            "insert into events values (9, 'core.new_thing', 1, '{}', 'core', null, now())",
            "stored event 9 does not decode: unknown event type \"core.new_thing\"",
        ),
        (
            "create table restore_pending as
             select 'a.dump' as dump_ref, 1::bigint as at_seq, now() as restored_at",
            "this database was restored from a.dump, up to event 1, and no core boots on it: ",
        ),
        (
            "insert into schema_migrations (version) values (7)",
            "the database has schema 7, and this version knows schema 1 at most: ",
        ),
        (
            "alter table events rename to those_of_another_program",
            "postgres: db error: ERROR: relation \"events\" does not exist",
        ),
        (
            "create function no_delete() returns trigger language plpgsql as
             $$ begin raise exception 'not you'; end $$;
             create trigger no_delete before delete on projection
             for each row execute function no_delete()",
            "postgres: db error: ERROR: not you",
        ),
    ];
    for (fault, why) in faults {
        let db = test_db().await;
        let (mut store, state, sql, _) = booted(&db).await;
        sql.batch_execute(fault).await.unwrap();

        let refused = store.forget_projections(WAIT).await.unwrap_err();

        let refused = refused.to_string();
        let expected = format!("nothing is deleted: {why}");
        assert!(refused.starts_with(&expected), "{refused}");
        assert_eq!(stored(&sql).await, [of_this_version(&state)], "{fault}");
    }
}

#[tokio::test]
async fn a_forgotten_transaction_of_a_person_ends_the_deletion_after_the_wait() {
    let db = test_db().await;
    let (mut store, state, sql, _) = booted(&db).await;
    for held in ["select from projection for update", "lock table events"] {
        sql.batch_execute(&format!("begin; {held}")).await.unwrap();

        let refused = store.forget_projections(Duration::from_millis(50)).await;

        assert_eq!(
            refused.unwrap_err().to_string(),
            "nothing is deleted: another session of Postgres holds a lock on the log or on the \
             stored state, such as a `psql` with an open transaction. End that session, and run \
             this again"
        );
        assert_eq!(stored(&sql).await, [of_this_version(&state)]);
        sql.batch_execute("rollback").await.unwrap();
    }
    let forgotten = store.forget_projections(WAIT).await.unwrap();
    assert_eq!(forgotten.0, [of_this_version(&state)]);
}

const NOBODY_KNOWS: &str = "nobody knows whether the stored state is deleted, because the \
                            answer to the commit did not come: ";

/// What a person reads is true at whichever request the connection breaks. Only at the
/// commit does nobody know.
#[tokio::test]
async fn an_error_says_that_nothing_is_deleted_only_when_that_is_so() {
    let db = test_db().await;
    let (_, state, sql, _) = booted(&db).await;
    for lost in [Lost::Request, Lost::Answer] {
        let mut unknown = Vec::new();
        for at in 0.. {
            let cut = Cut::new(&db.url, at, lost);
            let tried = async {
                let mut store = Store::connect_as_core(&cut.url).await?;
                store.forget_projections(WAIT).await
            };
            let tried = tried.await;
            let deadline = Instant::now() + Duration::from_secs(60);
            while let Err(StoreError::AnotherCore { .. }) = Store::connect_as_core(&db.url).await {
                assert!(Instant::now() < deadline, "its session does not end");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let there = !stored(&sql).await.is_empty();
            let row = "insert into projection values ($1, $2, '{}') on conflict do nothing";
            let (name, seq) = of_this_version(&state);
            sql.execute(row, &[&name, &seq]).await.unwrap();
            if !cut.happened() {
                assert_eq!(tried.unwrap(), (vec![(name, seq)], state.last_seq));
                assert!(!there && at > 10, "{at}");
                break;
            }
            let error = tried.unwrap_err();
            let words = error.to_string();
            if matches!(error, ForgetError::Unknown(_)) {
                assert!(words.starts_with(NOBODY_KNOWS), "{words}");
                unknown.push(there);
            } else {
                assert!(
                    words.starts_with("nothing is deleted: postgres: "),
                    "{words}"
                );
                assert!(there, "{at}: {words}");
            }
        }
        // The last one is the commit. The one before it frees a statement, and the commit
        // can follow it before the connection breaks.
        assert_eq!(unknown.last(), Some(&(lost == Lost::Request)), "{lost:?}");
        assert!(unknown.len() <= 2, "{lost:?}: {unknown:?}");
    }
}

/// The deletion on a store whose connection Postgres loses at the request number `at` after
/// it was made, and a proxy hides that (F8-J25). What it says, and whether the row is there.
async fn deletion_that_gets_no_answer_at(at: u32) -> Option<(String, bool)> {
    let db = test_db().await;
    let (_, _, sql, _) = booted(&db).await;
    let cut = Cut::new(&db.url, u32::MAX, Lost::Unseen);
    let mut store = Store::connect_as_core(&cut.url).await.unwrap();
    cut.after(at);
    let tried = store.forget_projections(WAIT).await;
    if !cut.happened() {
        tried.unwrap();
        return None;
    }
    let there = !stored(&sql).await.is_empty();
    Some((tried.unwrap_err().to_string(), there))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deletion_that_gets_no_answer_at_any_request_ends_and_says_what_it_did() {
    let mut deletions = tokio::task::JoinSet::new();
    for at in 0..20 {
        deletions.spawn(deletion_that_gets_no_answer_at(at));
    }
    let ended = deletions.join_all().await;

    let never = "can come any more: Postgres has ended its session";
    let kept = format!("nothing is deleted: no answer from Postgres to the deletion {never}");
    let unknown = format!(
        "{NOBODY_KNOWS}no answer from Postgres to the commit {never}. Run this again: a second \
         time does no harm"
    );
    let (at_the_commit, before): (Vec<_>, Vec<_>) =
        ended.into_iter().flatten().partition(|it| it.0 == unknown);
    assert!(before.len() > 5, "{before:?}");
    assert!(
        before.iter().all(|it| *it == (kept.clone(), true)),
        "{before:?}"
    );
    // A lost commit is not carried out here, and the command cannot know that.
    assert!(!at_the_commit.is_empty() && at_the_commit.iter().all(|it| it.1));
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
