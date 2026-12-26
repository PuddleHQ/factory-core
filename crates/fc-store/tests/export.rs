//! What a dump by the programs of Postgres gets from the store (flow 8 §9).

use fc_domain::EventBody;
use fc_domain::model::CoreConfig;
use fc_domain::payload::CoreBooted;
use fc_domain::{RULES_VERSION, Timestamp};
use fc_store::client_env;
use fc_testkit::test_db;
use std::ffi::OsString;
use std::time::{Duration, Instant};
use tokio_postgres::NoTls;

fn boot(boot_id: &str) -> EventBody {
    EventBody::CoreBooted(CoreBooted {
        core_version: "0.1.0".into(),
        boot_id: boot_id.into(),
        at: Timestamp(0),
        config: CoreConfig::default(),
        rules_version: RULES_VERSION,
    })
}

#[tokio::test]
async fn an_export_tells_the_end_of_the_log_and_others_can_read_the_same_view() {
    let db = test_db().await;
    db.append(&[boot("first"), boot("second")]).await;
    let mut store = db.store().await;
    let export = store.export().await.unwrap();
    db.append(&[boot("third")]).await;

    let (mut client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let tx = client.transaction().await.unwrap();
    tx.batch_execute(&format!(
        "set transaction isolation level repeatable read; set transaction snapshot '{}'",
        export.snapshot
    ))
    .await
    .unwrap();
    let max = "select max(seq) from events";
    let seen: i64 = tx.query_one(max, &[]).await.unwrap().get(0);
    tx.rollback().await.unwrap();
    let mut events = Vec::new();
    let each = |event: &[u8]| events.push(String::from_utf8(event.to_vec()).unwrap());
    export.each_event(each).await.unwrap();

    assert_eq!((export.at_seq, export.events, seen), (2, 2, 2));
    let starts: Vec<_> = events
        .iter()
        .map(|event| event.split('{').next().unwrap())
        .collect();
    assert_eq!(starts, ["1\tcore.booted\t2\t", "2\tcore.booted\t2\t"]);
    // Any column that differs makes another text.
    let second = &events[1];
    assert!(second.contains("\"boot_id\": \"second\""), "{second}");
    let ending = second.rsplit('\t').take(3).collect::<Vec<_>>();
    assert_eq!(ending[1..], ["\\N", "core"]);
    // In microseconds, and after the year 2025.
    let recorded: i64 = ending[0].trim_end().parse().unwrap();
    assert!((1_767_000_000_000_000..10_000_000_000_000_000).contains(&recorded));

    let snapshot = export.snapshot.clone();
    drop(export);
    // The end of the view is sent before this, on the same connection.
    store.lock_for_dump().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let gone = format!(
        "set transaction isolation level repeatable read; set transaction snapshot '{snapshot}'"
    );
    tx.batch_execute(&gone).await.unwrap_err();
}

#[tokio::test]
async fn an_export_tells_a_log_with_a_hole_and_an_empty_one() {
    let db = test_db().await;
    let mut store = db.store().await;
    let export = store.export().await.unwrap();
    assert_eq!((export.at_seq, export.events), (0, 0));
    drop(export);
    db.append(&[boot("1"), boot("2"), boot("3")]).await;
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
        .batch_execute("alter table events disable trigger user; delete from events where seq = 2")
        .await
        .unwrap();
    let export = store.export().await.unwrap();
    assert_eq!((export.at_seq, export.events), (3, 2));
}

#[tokio::test]
async fn one_dump_of_a_database_has_the_lock_until_it_gives_it_back_or_its_connection_ends() {
    let (db, other) = (test_db().await, test_db().await);
    let (first, second) = (db.store().await, db.store().await);

    assert!(first.lock_for_dump().await.unwrap());
    assert!(!second.lock_for_dump().await.unwrap());
    assert!(other.store().await.lock_for_dump().await.unwrap());
    first.unlock_for_dump().await.unwrap();
    assert!(second.lock_for_dump().await.unwrap());
    second.unlock_for_dump().await.unwrap();
    assert!(first.lock_for_dump().await.unwrap());
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !second.lock_for_dump().await.unwrap() {
        assert!(Instant::now() < deadline, "the lock is free");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn the_environment_says_what_the_url_says() {
    let env = |url: &str| client_env(url).unwrap();
    let set = |pairs: &[(&'static str, &str)]| -> Vec<(&'static str, OsString)> {
        pairs.iter().map(|(k, v)| (*k, OsString::from(v))).collect()
    };
    assert_eq!(
        env("postgresql://me:p%40ss@%2Frun%2Fpg:5433/core"),
        set(&[
            ("PGHOST", "/run/pg"),
            ("PGPORT", "5433"),
            ("PGUSER", "me"),
            ("PGDATABASE", "core"),
            ("PGPASSWORD", "p@ss"),
            ("PGSSLMODE", "disable"),
        ])
    );
    assert_eq!(
        env("postgresql://a:1,b:2"),
        set(&[
            ("PGHOST", "a,b"),
            ("PGPORT", "1,2"),
            ("PGSSLMODE", "disable"),
        ])
    );
    assert_eq!(
        env("postgresql://h/db?hostaddr=10.0.0.1"),
        set(&[
            ("PGHOST", "h"),
            ("PGHOSTADDR", "10.0.0.1"),
            ("PGPORT", "5432"),
            ("PGDATABASE", "db"),
            ("PGSSLMODE", "disable"),
        ])
    );
    assert_eq!(
        env("hostaddr=10.0.0.1,10.0.0.2 user=me"),
        set(&[
            ("PGHOSTADDR", "10.0.0.1,10.0.0.2"),
            ("PGPORT", ""),
            ("PGUSER", "me"),
            ("PGSSLMODE", "disable"),
        ])
    );
    assert_eq!(
        client_env("postgresql://me:secret@h:port/db")
            .unwrap_err()
            .to_string(),
        "the database URL does not parse (not shown, it can hold the password)"
    );
}
