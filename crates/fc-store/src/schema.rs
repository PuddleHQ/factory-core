//! The schema of the event store (D-f1, J85), as ordered migrations.

use crate::StoreError;
use tokio_postgres::Client;

/// Applied in order, each in its own transaction. Append only: a released
/// migration is never edited.
const MIGRATIONS: &[&str] = &[
    // 1: the append-only event log and the projection snapshot.
    "
    create table events (
        seq             bigint primary key,
        type            text        not null,
        version         integer     not null,
        payload         jsonb       not null,
        actor           text        not null,
        idempotency_key text        unique,
        recorded_at     timestamptz not null
    );

    create function events_are_append_only() returns trigger language plpgsql as $$
    begin
        raise exception 'events is append-only: rows are never updated or deleted';
    end $$;

    create trigger events_no_update_or_delete
        before update or delete on events
        for each row execute function events_are_append_only();
    create trigger events_no_truncate
        before truncate on events
        for each statement execute function events_are_append_only();

    create table projection (
        name text   primary key,
        seq  bigint not null,
        data jsonb  not null
    );
    ",
];

/// An arbitrary constant: the advisory lock that serialises migrators.
const MIGRATION_LOCK: i64 = 0x0066_635f_6d69_6772;

/// Refuses a schema that a newer version made. This one would read and write
/// past what it does not know, such as a mark that a boot has to heed.
pub(crate) async fn migrate(client: &mut Client) -> Result<(), StoreError> {
    client
        .batch_execute(
            "create table if not exists schema_migrations (
                 version    integer     primary key,
                 applied_at timestamptz not null default now()
             )",
        )
        .await?;
    let found: i32 = client
        .query_one(
            "select coalesce(max(version), 0) from schema_migrations",
            &[],
        )
        .await?
        .get(0);
    let known = i32::try_from(MIGRATIONS.len())?;
    if found > known {
        return Err(StoreError::NewerSchema { found, known });
    }
    for (index, migration) in MIGRATIONS.iter().enumerate() {
        let version = i32::try_from(index + 1)?;
        let tx = client.transaction().await?;
        tx.execute("select pg_advisory_xact_lock($1)", &[&MIGRATION_LOCK])
            .await?;
        let applied = tx
            .query_opt(
                "select 1 from schema_migrations where version = $1",
                &[&version],
            )
            .await?
            .is_some();
        if !applied {
            tx.batch_execute(migration).await?;
            tx.execute(
                "insert into schema_migrations (version) values ($1)",
                &[&version],
            )
            .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}
