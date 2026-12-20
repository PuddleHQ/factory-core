//! One embedded Postgres server per test binary, and a fresh database per
//! test.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use fc_store::Store;
use postgresql_embedded::PostgreSQL;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::OnceCell;
use tokio_postgres::NoTls;

/// The server of this test binary. It is started by the first test that asks
/// for a database and outlives every test.
struct Server {
    /// Kept so that its settings stay readable; a static is never dropped,
    /// so stopping the server is the watchdog's job.
    postgres: PostgreSQL,
}

static SERVER: OnceCell<Server> = OnceCell::const_new();
static NEXT_DB: AtomicU32 = AtomicU32::new(1);

/// Stops the server and removes its files once this process is gone,
/// however it ended: a static has no destructor, and a test binary can be
/// killed. The watchdog runs in its own session so that an interrupt aimed
/// at the test run does not take it down first. The password file sits in a
/// temporary directory of its own; `rmdir` removes that only if it is empty.
fn spawn_watchdog(postgres: &PostgreSQL) {
    let settings = postgres.settings();
    // After the parent is gone, a `pg_ctl start` it left behind may still be
    // bringing the server up: give it a moment, then stop whatever runs.
    let script = r#"
        while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
        sleep 1
        while kill -INT "$(head -n 1 "$2/postmaster.pid" 2>/dev/null)" 2>/dev/null; do sleep 0.2; done
        rm -rf "$2"
        rm -f "$3"
        rmdir "$(dirname "$3")" 2>/dev/null
    "#;
    // `setsid --fork` returns at once and leaves the watchdog detached, so
    // there is no child of this process to reap.
    let launched = Command::new("setsid")
        .args(["--fork", "sh", "-c", script, "fc-testkit-watchdog"])
        .arg(std::process::id().to_string())
        .arg(&settings.data_dir)
        .arg(&settings.password_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("setsid and sh are available to watch the embedded Postgres");
    assert!(launched.success(), "the Postgres watchdog starts");
}

async fn start() -> Server {
    let mut postgres = PostgreSQL::default();
    // Before anything exists on disk, so a kill during startup is covered too.
    spawn_watchdog(&postgres);
    postgres
        .setup()
        .await
        .expect("the bundled Postgres installs");
    if let Err(error) = postgres.start().await {
        // The watchdog removes the data directory once this process is gone,
        // and the server's reason for not starting is in a file there.
        let log = std::fs::read_to_string(postgres.settings().data_dir.join("start.log"))
            .unwrap_or_else(|e| format!("(no start.log: {e})"));
        panic!("the embedded Postgres starts: {error}\nits log:\n{log}");
    }
    Server { postgres }
}

/// A database of its own on the binary's server, with the store's schema.
pub struct TestDb {
    pub name: String,
    pub url: String,
}

impl TestDb {
    /// A new connection to this database.
    pub async fn store(&self) -> Store {
        Store::connect(&self.url)
            .await
            .expect("the test database accepts connections")
    }
}

/// Creates a fresh database and migrates it.
pub async fn test_db() -> TestDb {
    let server = SERVER.get_or_init(start).await;
    let settings = server.postgres.settings();
    let name = format!("fc_test_{}", NEXT_DB.fetch_add(1, Ordering::Relaxed));

    let (admin, connection) = tokio_postgres::connect(&settings.url("postgres"), NoTls)
        .await
        .expect("the embedded Postgres accepts connections");
    tokio::spawn(connection);
    admin
        .batch_execute(&format!("create database {name}"))
        .await
        .expect("a test database can be created");

    let db = TestDb {
        url: settings.url(&name),
        name,
    };
    db.store()
        .await
        .migrate()
        .await
        .expect("the schema migrates");
    db
}
