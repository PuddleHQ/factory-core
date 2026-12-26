//! One embedded Postgres server per test binary, and a fresh database per
//! test.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::EventBody;
use fc_store::Store;
use postgresql_embedded::{PostgreSQL, Settings};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::OnceCell;
use tokio_postgres::NoTls;

/// Names the socket file, `.s.PGSQL.<port>`, and nothing else: the server
/// takes no TCP port, so every server can use the same number.
const SOCKET_PORT: u16 = 5432;

/// An embedded server. [`test_db`] shares one among the tests of a binary: the
/// first test that asks for a database starts it. A test that stops its server
/// starts one of its own.
pub struct TestServer {
    /// Dropping it stops the server and removes its files. A static is never
    /// dropped, so for the shared server that is the watchdog's job.
    postgres: PostgreSQL,
}

impl TestServer {
    pub async fn start() -> Self {
        let mut postgres = PostgreSQL::new(settings());
        // Before anything exists on disk, so a kill during startup is covered too.
        spawn_watchdog(&postgres);
        set_up(&mut postgres)
            .await
            .expect("the bundled Postgres installs");
        let mut server = Self { postgres };
        server.start_again().await;
        server
    }

    /// The folder of `pg_dump` and `pg_restore`.
    #[must_use]
    pub fn bin_dir(&self) -> PathBuf {
        self.postgres.settings().binary_dir()
    }

    /// Ends every connection and stops the server. Its databases stay.
    pub async fn stop(&self) {
        self.postgres
            .stop()
            .await
            .expect("the embedded Postgres stops");
    }

    /// Starts the server after [`TestServer::stop`], at the same URL.
    pub async fn start_again(&mut self) {
        if let Err(error) = self.postgres.start().await {
            // The watchdog removes the data directory once this process is gone,
            // and the server's reason for not starting is in a file there.
            let log = std::fs::read_to_string(self.postgres.settings().data_dir.join("start.log"))
                .unwrap_or_else(|e| format!("(no start.log: {e})"));
            panic!("the embedded Postgres starts: {error}\nits log:\n{log}");
        }
    }

    /// Creates a fresh database on this server and migrates it.
    pub async fn db(&self) -> TestDb {
        let name = format!("fc_test_{}", NEXT_DB.fetch_add(1, Ordering::Relaxed));

        let (admin, connection) = tokio_postgres::connect(&self.url("postgres"), NoTls)
            .await
            .expect("the embedded Postgres accepts connections");
        tokio::spawn(connection);
        admin
            .batch_execute(&format!("create database {name}"))
            .await
            .expect("a test database can be created");

        let db = TestDb {
            url: self.url(&name),
            name,
        };
        db.store()
            .await
            .migrate()
            .await
            .expect("the schema migrates");
        db
    }

    /// The URL of a database on this server. The host is the directory of
    /// the server's socket.
    fn url(&self, database: &str) -> String {
        let settings = self.postgres.settings();
        format!(
            "postgresql://{}:{}@{}:{SOCKET_PORT}/{database}",
            settings.username,
            settings.password,
            url_host(&settings.data_dir),
        )
    }
}

/// A directory as the host of a connection URL: `/` and every other byte
/// that is not an unreserved URL character is percent-encoded.
pub(crate) fn url_host(dir: &Path) -> String {
    let mut host = String::new();
    for &byte in dir.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            host.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            write!(host, "%{byte:02X}").ok();
        }
    }
    host
}

static SERVER: OnceCell<TestServer> = OnceCell::const_new();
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

/// A server that listens on a Unix socket in its own data directory and on
/// no TCP port. A TCP port has to be chosen before the server binds it, and
/// another process can take it in between; the server then does not start.
/// A path in a directory that only this server has cannot be taken.
fn settings() -> Settings {
    let defaults = Settings::default();
    Settings {
        socket_dir: Some(defaults.data_dir.clone()),
        port: SOCKET_PORT,
        configuration: HashMap::from([("listen_addresses".to_owned(), String::new())]),
        ..defaults
    }
}

/// `PostgreSQL::setup`, with one process at a time that installs.
///
/// Alone, `setup` lets every process that finds no installation unpack one of
/// its own and rename it into place, and the rename fails when another process
/// was first. The file it calls a lock keeps nobody out.
///
/// The kernel drops this lock with the process that holds it, however that
/// ends. What a killed process leaves behind is no installation: `setup`
/// unpacks beside it, and the rename comes last.
///
/// # Errors
///
/// The lock cannot be taken, or `setup` fails.
pub async fn set_up(postgres: &mut PostgreSQL) -> postgresql_embedded::Result<()> {
    let installation = postgres.settings().installation_dir.clone();
    let mut lock = None;
    if let Some(parent) = installation.parent()
        && !installation.exists()
    {
        std::fs::create_dir_all(parent)?;
        let file = File::create(parent.join("fc-testkit.lock"))?;
        file.lock()?;
        // Those that waited for the installation make their data directories
        // at the same time.
        lock = (!installation.exists()).then_some(file);
    }
    let done = postgres.setup().await;
    drop(lock);
    done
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

    /// Appends `bodies` to the log as the core's, whatever a rule would have
    /// decided. The core that starts next goes on from there. Such a log does
    /// not replay.
    pub async fn append(&self, bodies: &[EventBody]) {
        let (client, connection) = tokio_postgres::connect(&self.url, NoTls)
            .await
            .expect("the test database accepts connections");
        tokio::spawn(connection);
        for body in bodies {
            let envelope = body.to_envelope();
            let version = i32::try_from(envelope.version).expect("a version is small");
            client
                .execute(
                    "insert into events (seq, type, version, payload, actor, recorded_at) \
                     select coalesce(max(seq), 0) + 1, $1, $2, $3, 'core', now() from events",
                    &[&envelope.event_type, &version, &envelope.payload],
                )
                .await
                .expect("the event is new");
        }
    }
}

/// Creates a fresh database on the server of this test binary and migrates it.
pub async fn test_db() -> TestDb {
    test_server().await.db().await
}

/// The server that the tests of this binary share. Do not stop it.
pub async fn test_server() -> &'static TestServer {
    SERVER.get_or_init(TestServer::start).await
}
