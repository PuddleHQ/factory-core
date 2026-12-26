//! What a dump by the programs of Postgres needs of the store (flow 8 §9).

use crate::{Store, StoreError};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use tokio_postgres::config::Host;
use tokio_postgres::{IsolationLevel, Transaction};
use tokio_stream::StreamExt as _;

/// One view of the database that `pg_dump --snapshot` can read too, for as long
/// as this is held. Meanwhile Postgres cleans up nothing that the view still has.
pub struct Export<'a> {
    tx: Transaction<'a>,
    pub snapshot: String,
    /// The number of the last event in the view, 0 without one.
    pub at_seq: u64,
    /// How many events the view has: `at_seq`, unless the log has a hole.
    pub events: u64,
}

/// An arbitrary constant: the advisory lock that lets one dump run at a time.
const DUMP_LOCK: i64 = 0x0066_635f_6475_6d70;

impl Store {
    /// Takes the lock of a dump until this connection ends. `false` when another
    /// dump of the database has it. No core waits for it.
    pub async fn lock_for_dump(&self) -> Result<bool, StoreError> {
        let row = self
            .client
            .query_one("select pg_try_advisory_lock($1)", &[&DUMP_LOCK])
            .await?;
        Ok(row.get(0))
    }

    /// Gives the lock back. The end of the connection does that too, but only once
    /// Postgres has seen it.
    pub async fn unlock_for_dump(&self) -> Result<(), StoreError> {
        let unlock = "select pg_advisory_unlock($1)";
        self.client.execute(unlock, &[&DUMP_LOCK]).await?;
        Ok(())
    }

    pub async fn export(&mut self) -> Result<Export<'_>, StoreError> {
        let tx = self
            .client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        let row = tx
            .query_one(
                "select pg_export_snapshot(), coalesce(max(seq), 0), count(*) from events",
                &[],
            )
            .await?;
        Ok(Export {
            snapshot: row.get(0),
            at_seq: u64::try_from(row.get::<_, i64>(1))?,
            events: u64::try_from(row.get::<_, i64>(2))?,
            tx,
        })
    }
}

impl Export<'_> {
    /// Calls `each` with every event in the order of the log, as one text of all
    /// its columns. Two events have the same text only when they are the same.
    pub async fn each_event(&self, mut each: impl FnMut(&[u8])) -> Result<(), StoreError> {
        // A time as a number: its text depends on the settings of the session.
        let rows = self
            .tx
            .copy_out(
                "copy (select seq, type, version, payload, actor, idempotency_key,
                              (extract(epoch from recorded_at) * 1000000)::bigint
                       from events order by seq) to stdout",
            )
            .await?;
        let mut rows = std::pin::pin!(rows);
        // Postgres sends one message for each row.
        while let Some(row) = rows.next().await {
            each(&row?);
        }
        Ok(())
    }
}

/// The name of the database at `url`: without one, Postgres takes the user's.
pub fn database_of(url: &str) -> Result<String, StoreError> {
    let config = Store::config(url)?;
    let name = config.get_dbname().or_else(|| config.get_user());
    Ok(name.unwrap_or_default().to_owned())
}

/// The environment in which a program of Postgres connects to the database at
/// `url`. The URL is no argument for it: every user of the machine can read the
/// arguments of a process, and the URL has the password.
pub fn client_env(url: &str) -> Result<Vec<(&'static str, OsString)>, StoreError> {
    let config = Store::config(url)?;
    let hosts: Vec<String> = config
        .get_hosts()
        .iter()
        .map(|host| match host {
            Host::Tcp(name) => name.clone(),
            Host::Unix(dir) => dir.display().to_string(),
        })
        .collect();
    let addresses = config.get_hostaddrs().iter().map(ToString::to_string);
    let addresses = addresses.collect::<Vec<_>>().join(",");
    let ports: Vec<String> = config.get_ports().iter().map(u16::to_string).collect();
    let text = |value: Option<&str>| value.map(OsString::from);
    let password = config
        .get_password()
        .map(|password| OsString::from_vec(password.to_vec()));
    let env = [
        (
            "PGHOST",
            (!hosts.is_empty()).then(|| hosts.join(",").into()),
        ),
        (
            "PGHOSTADDR",
            (!addresses.is_empty()).then(|| addresses.into()),
        ),
        ("PGPORT", Some(ports.join(",").into())),
        ("PGUSER", text(config.get_user())),
        ("PGDATABASE", text(config.get_dbname())),
        ("PGPASSWORD", password),
        // As `Store::connect`.
        ("PGSSLMODE", Some("disable".into())),
    ];
    let set = env
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)));
    Ok(set.collect())
}
