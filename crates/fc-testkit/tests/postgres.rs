//! The embedded Postgres server that `test_db` starts.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_testkit::test_db;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio_postgres::NoTls;

/// A TCP port has to be chosen before the server binds it, and another
/// process can take it in between; the server then does not start. A server
/// that listens on no TCP address cannot lose that race.
#[tokio::test]
async fn the_test_server_takes_no_tcp_port() {
    let db = test_db().await;
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let row = client
        .query_one(
            "select current_setting('listen_addresses'), inet_server_port()",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "", "the addresses it listens on");
    assert_eq!(
        row.get::<_, Option<i32>>(1),
        None,
        "the TCP port this connection arrived on"
    );
}

/// Starts a process that asks for a database, on a machine whose home
/// directory is `home`.
fn process_with_a_database(home: &Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_test_server_takes_no_tcp_port"])
        .env("HOME", home)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

/// The directories into which a process unpacks, or unpacked and was killed.
fn unpacked(home: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(home.join(".theseus/postgresql"));
    let names = entries.into_iter().flatten().map(|entry| {
        let name = entry.unwrap().file_name();
        name.into_string().unwrap()
    });
    names.filter(|name| name.starts_with(".tmp")).collect()
}

/// nextest runs each test in a process of its own. On a machine without an
/// installation several of them need one at the same moment, and one of them
/// can be killed while it unpacks.
#[test]
fn one_process_at_a_time_installs_postgres() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let mut killed = process_with_a_database(home);
    while unpacked(home).is_empty() {
        assert_eq!(killed.try_wait().unwrap(), None, "it unpacks first");
        std::thread::sleep(Duration::from_millis(1));
    }
    killed.kill().unwrap();
    killed.wait().unwrap();
    let left = unpacked(home);
    let installed = home.join(".theseus/postgresql/19.0.0");
    assert!(!installed.exists(), "half an installation is none");

    let mut processes: Vec<Child> = (0..3).map(|_| process_with_a_database(home)).collect();
    let mut seen = BTreeSet::new();
    while processes
        .iter_mut()
        .any(|process| process.try_wait().unwrap().is_none())
    {
        seen.extend(unpacked(home));
        std::thread::sleep(Duration::from_millis(1));
    }

    let passed = processes.iter_mut().map(|p| p.wait().unwrap().success());
    assert_eq!(passed.collect::<Vec<_>>(), [true; 3]);
    assert!(installed.exists());
    assert_eq!(seen.difference(&left).count(), 1, "one of them unpacks");
}
