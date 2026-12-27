//! The schema of the event store (D-f1, J85), as ordered migrations.

use crate::StoreError;
use std::collections::BTreeSet;
use tokio_postgres::{Client, GenericClient, Transaction};

/// Applied in order, each in its own transaction. Append only: a released
/// migration is never edited.
///
/// A check on a column is on `text`, never on `varchar`: Postgres prints that one
/// in other words after a dump and a restore, and [`check`] then takes it for a
/// changed part.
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

/// Which migrations a database has. Made before the first one.
const APPLIED: &str = "
    create table if not exists schema_migrations (
        version    integer     primary key,
        applied_at timestamptz not null default now()
    )";

/// Every part of the schema at the front of the search path, one line each. The
/// names in them have no schema.
const PARTS: &str = "
    with here as (select oid from pg_namespace where nspname = current_schema())
    select format('column %s.%s %s%s%s', relname, attname, format_type(atttypid, atttypmod),
                  case when attnotnull then ' not null' end,
                  ' default ' || pg_get_expr(adbin, adrelid, true))
    from pg_class c join here on relnamespace = here.oid
    join pg_attribute a on attrelid = c.oid and attnum > 0 and not attisdropped
    left join pg_attrdef on adrelid = attrelid and adnum = attnum
    where relkind = 'r'
    union all
    -- A column that takes no null says so above.
    select format('constraint %s of %s: %s', conname, relname, pg_get_constraintdef(k.oid, true))
    from pg_constraint k join here on connamespace = here.oid join pg_class c on c.oid = conrelid
    where contype <> 'n'
    union all
    select format('index %s%s', pg_get_indexdef(indexrelid, 0, true),
                  case when not indisvalid then ' (not valid)' end)
    from pg_index join pg_class c on c.oid = indexrelid join here on relnamespace = here.oid
    union all
    select format('trigger %s%s', pg_get_triggerdef(t.oid, true),
                  case when tgenabled <> 'O' then ' (not as made)' end)
    from pg_trigger t join pg_class c on c.oid = tgrelid join here on relnamespace = here.oid
    where not tgisinternal
    union all
    select format('function %s: %s', p.oid::regprocedure, prosrc)
    from pg_proc p join here on pronamespace = here.oid";

/// An arbitrary constant: the advisory lock that serialises migrators.
const MIGRATION_LOCK: i64 = 0x0066_635f_6d69_6772;

/// Refuses a schema that a newer version made. This one would read and write
/// past what it does not know, such as a mark that a boot has to heed.
pub(crate) async fn migrate(client: &mut Client) -> Result<(), StoreError> {
    client.batch_execute(APPLIED).await?;
    applied(client).await?;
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

/// The version of the schema that the database has.
pub(crate) async fn applied(client: &impl GenericClient) -> Result<usize, StoreError> {
    let sql = "select coalesce(max(version), 0) from schema_migrations";
    let found: i32 = client.query_one(sql, &[]).await?.get(0);
    let known = i32::try_from(MIGRATIONS.len())?;
    if found > known {
        return Err(StoreError::NewerSchema { found, known });
    }
    Ok(usize::try_from(found)?)
}

/// Fails when a part of what the migrations make is missing or changed. Those that
/// the database does not have yet do not count, and neither does what it has beside
/// that.
pub(crate) async fn check(client: &mut Client) -> Result<(), StoreError> {
    let applied = applied(client).await?;
    // Makes the schema a second time, and never commits it.
    let tx = client.transaction().await?;
    let there = parts(&tx).await?;
    tx.batch_execute("create schema fc_as_made; set local search_path = fc_as_made")
        .await?;
    tx.batch_execute(APPLIED).await?;
    for migration in MIGRATIONS.iter().take(applied) {
        tx.batch_execute(migration).await?;
    }
    let made = parts(&tx).await?;
    tx.rollback().await?;
    let missing: Vec<String> = made.difference(&there).cloned().collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(StoreError::Incomplete(missing))
}

async fn parts(tx: &Transaction<'_>) -> Result<BTreeSet<String>, StoreError> {
    let rows = tx.query(PARTS, &[]).await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}
