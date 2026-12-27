//! What a restore needs of Postgres (flow 8 §9, F8-J20): a new database under a
//! name of its own, the mark that no core boots on, and the rename.

use crate::limit::{Watch, connected};
use crate::{
    CORE_LOCK, SESSION, Store, StoreError, cores, nul, projection, projection_name, schema,
};
use tokio_postgres::error::{DbError, Severity};
use tokio_postgres::types::ToSql;
use tokio_postgres::{Client, Config, GenericClient, Row};

/// No core writes to a database with this. The trigger also stops a version that
/// does not know the mark: the boot records its first event before it serves.
const MARK: &str = "
    create table if not exists restore_pending (
        dump_ref    text        not null,
        at_seq      bigint      not null,
        restored_at timestamptz not null default now()
    );
    create or replace function no_event_after_a_restore() returns trigger language plpgsql as $$
    begin
        raise exception 'this database was restored from a dump, and no core may write to it yet';
    end $$;
    create or replace trigger events_wait_for_the_restored_boot
        before insert on events
        for each statement execute function no_event_after_a_restore();
";

/// The name of a new database: a small letter, and then small letters, digits
/// and `_`. So it means the same with and without quotes, in SQL and in a URL,
/// and Postgres does not shorten it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseName(String);

impl DatabaseName {
    /// The most bytes that Postgres keeps of a name.
    pub const MAX: usize = 63;

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let fits = name.len() <= Self::MAX
            && name.starts_with(|first: char| first.is_ascii_lowercase())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        fits.then(|| Self(name.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// For SQL. Without the quotes `user` and `order` are no names.
    fn quoted(&self) -> String {
        quoted(&self.0)
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The statement with which a person drops the database `name`.
#[must_use]
pub fn drop_statement(name: &str) -> String {
    format!("drop database {};", quoted(name))
}

/// A database that [`Server::create`] made. The number stays the same when the
/// name changes, and no other database gets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made(u32);

/// Why [`Server::create`] or [`Server::rename`] gives no result.
#[derive(Debug)]
pub enum Failed {
    /// Postgres did not do it.
    Refused(StoreError),
    /// Postgres can have done it, or can still do it: it carries out what it
    /// got, also when the connection breaks meanwhile.
    Unknown(StoreError),
}

impl From<StoreError> for Failed {
    /// An answer that did not come.
    fn from(error: StoreError) -> Self {
        Self::Unknown(error)
    }
}

impl From<Failed> for StoreError {
    fn from(failed: Failed) -> Self {
        let (Failed::Refused(error) | Failed::Unknown(error)) = failed;
        error
    }
}

impl Failed {
    /// Of a statement that changes a database. An error ends the statement, and
    /// what is worse ends the connection.
    fn of(error: tokio_postgres::Error) -> Self {
        let answer = error.as_db_error().and_then(DbError::parsed_severity);
        if answer == Some(Severity::Error) {
            Self::Refused(error.into())
        } else {
            Self::Unknown(error.into())
        }
    }
}

/// A connection beside the databases of the core, in the one named `postgres`.
pub struct Server {
    client: Client,
    config: Config,
    pid: i32,
}

impl Server {
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let mut config = Store::config(url)?;
        config.dbname("postgres");
        connected(async {
            let Store { client, pid, .. } = Store::open(&config).await?;
            // It is quiet for as long as `pg_restore` runs.
            let quiet = "set idle_session_timeout = 0";
            client.batch_execute(quiet).await?;
            Ok(Self {
                client,
                pid,
                config: config.clone(),
            })
        })
        .await
    }

    /// Watches over a call that has no limit, on this connection.
    #[must_use]
    pub fn watch(&self) -> Watch {
        Watch {
            config: self.config.clone(),
            pid: self.pid,
        }
    }

    /// Watches over a call on another connection to this server. Its looks go
    /// beside the database of `store`, which nobody else may be on when it gets
    /// another name.
    #[must_use]
    pub fn watch_of(&self, store: &Store) -> Watch {
        Watch {
            config: self.config.clone(),
            pid: store.pid,
        }
    }

    async fn rows(
        &self,
        call: &str,
        sql: &str,
        values: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, StoreError> {
        let asked = async { Ok(self.client.query(sql, values).await?) };
        self.watch().over(call, asked).await
    }

    /// Carries out a statement that can wait for a lock of another session.
    async fn change(&self, call: &str, sql: &str) -> Result<(), Failed> {
        let asked = async { self.client.batch_execute(sql).await.map_err(Failed::of) };
        self.watch().over(call, asked).await
    }

    /// The names of all databases.
    pub async fn databases(&self) -> Result<Vec<String>, StoreError> {
        let sql = "select datname::text from pg_database order by 1";
        let rows = self.rows("the list of the databases", sql, &[]).await?;
        Ok(rows.iter().map(|row| row.get(0)).collect())
    }

    /// Each database that a core or a restore holds, with who does, also when it
    /// takes no connection.
    pub async fn cores(&self) -> Result<Vec<(String, String)>, StoreError> {
        let asked = cores(&self.client);
        self.watch().over("the list of the cores", asked).await
    }

    /// The clients that are on `database`, besides this one and a core that has
    /// the lock. Postgres hides what a session of another user is. One without a
    /// user is no client.
    pub async fn sessions_on(&self, database: &str) -> Result<Vec<String>, StoreError> {
        let sql = format!(
            "select {SESSION} from pg_stat_activity
             where datname = $1 and pid <> pg_backend_pid() and usesysid is not null
               and coalesce(backend_type, 'client backend') = 'client backend'
               and not exists (
                   select from pg_locks held where held.pid = pg_stat_activity.pid
                     and locktype = 'advisory' and granted and objsubid = 1
                     and (classid::bigint << 32) + objid::bigint = $2)
             order by backend_start"
        );
        let values: [&(dyn ToSql + Sync); 2] = [&database, &CORE_LOCK];
        let rows = self.rows("the list of the sessions", &sql, &values).await?;
        Ok(rows.iter().map(|row| row.get(0)).collect())
    }

    /// Makes an empty database. Postgres refuses when the name is taken.
    pub async fn create(&self, name: &DatabaseName) -> Result<Made, Failed> {
        // `template1` can hold what somebody added, and the dump then collides.
        let sql = format!(
            "create database {} template template0 encoding 'UTF8'",
            name.quoted()
        );
        self.change("`create database`", &sql).await?;
        let sql = "select oid from pg_database where datname = $1";
        // The database is there by now, whatever the error is.
        let asked = async { Ok(self.client.query_one(sql, &[&name.0]).await?) };
        let row = self.watch().over("its number", asked).await;
        Ok(Made(row.map_err(Failed::Unknown)?.get(0)))
    }

    /// The name that a database has now. `None` when it is gone.
    pub async fn name_of(&self, made: Made) -> Result<Option<String>, StoreError> {
        let sql = "select datname::text from pg_database where oid = $1";
        let rows = self
            .rows("the name of the database", sql, &[&made.0])
            .await?;
        Ok(rows.first().map(|row| row.get(0)))
    }

    /// Postgres refuses when the new name is taken, also when that happens now.
    pub async fn rename(&self, from: &DatabaseName, to: &DatabaseName) -> Result<(), Failed> {
        let sql = format!("alter database {} rename to {}", from.quoted(), to.quoted());
        self.change("`alter database`", &sql).await
    }

    /// Drops the database `name` when it is still the one that was `made`, and
    /// ends the connections to it. `false` when it is not.
    pub async fn drop_made(&self, name: &DatabaseName, made: Made) -> Result<bool, StoreError> {
        let ours = self.name_of(made).await?.as_ref() == Some(&name.0);
        if ours {
            let sql = format!("drop database {} with (force)", name.quoted());
            self.change("`drop database`", &sql).await?;
        }
        Ok(ours)
    }
}

impl Store {
    /// Connects to another database of the same server.
    pub async fn connect_beside(url: &str, name: &DatabaseName) -> Result<Self, StoreError> {
        let mut config = Self::config(url)?;
        config.dbname(&name.0);
        connected(Self::open(&config)).await
    }

    /// Ends a restore: brings the schema to this version, writes the state that
    /// the events give, and marks the database. `false` when the dump had another
    /// state for the same events. Fails when it lacks a part of the schema: a
    /// damaged dump can restore without one, and the events do not show that.
    pub async fn finish_restore(&mut self, dump: &str, at_seq: u64) -> Result<bool, StoreError> {
        schema::migrate(&mut self.client).await?;
        schema::check(&mut self.client).await?;
        let state = self.rebuild().await?;
        let stored = projection(&self.client).await?;
        let agrees = stored.is_none_or(|(seq, stored)| seq != at_seq || stored == state);
        let at_seq = i64::try_from(at_seq)?;
        let tx = self.client.transaction().await?;
        tx.execute(
            "insert into projection (name, seq, data) values ($1, $2, $3)
             on conflict (name) do update set seq = excluded.seq, data = excluded.data",
            &[
                &projection_name(),
                &at_seq,
                &nul::escape_json(serde_json::to_value(&state)?),
            ],
        )
        .await?;
        tx.batch_execute(MARK).await?;
        tx.execute(
            "insert into restore_pending (dump_ref, at_seq) values ($1, $2)",
            &[&dump, &at_seq],
        )
        .await?;
        tx.commit().await?;
        Ok(agrees)
    }
}

/// Fails with [`StoreError::Restored`] on a database with the mark.
pub(crate) async fn refuse_a_restored(client: &impl GenericClient) -> Result<(), StoreError> {
    let there = "select to_regclass('restore_pending') is not null";
    if !client.query_one(there, &[]).await?.get::<_, bool>(0) {
        return Ok(());
    }
    // A dump of a restored database brings the row of the earlier restore.
    let sql = "select dump_ref, at_seq from restore_pending order by restored_at desc limit 1";
    client.query_opt(sql, &[]).await?.map_or(Ok(()), |row| {
        Err(StoreError::Restored {
            dump: row.get(0),
            at_seq: row.get(1),
        })
    })
}
