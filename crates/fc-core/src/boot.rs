//! Steps 1 and 2 of the boot (flow 8 §2): the first connection to Postgres, the
//! schema and the state. And `factory-core forget-projection`, after which a boot folds
//! the log, and the list of the last boots.

use crate::stops::utc;
use fc_domain::{Span, State};
use fc_proto::operator::v1 as pb;
use fc_store::{Store, StoreError};
use std::time::Duration;

/// A server that takes a connection and says nothing is tried again too.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// The wait after the `failed`th try in a row, counted from 0.
#[must_use]
pub fn retry_after(failed: u32) -> Duration {
    Duration::from_secs(1 << failed.min(5)).min(Duration::from_secs(30))
}

/// A boot that migrates for longer waits for a lock, or has much to do.
const SAY_AFTER: Duration = Duration::from_secs(2);

/// Steps 1 and 2 of the boot: a connection that holds the database, the schema and
/// the state. Nothing is recorded yet, so a boot that loses its connection begins
/// again, as [`connect`] waits for an outage (F8-J2). An exit would count against
/// the start limit of the supervisor.
///
/// # Errors
///
/// What no other connection puts right.
pub async fn load(url: &str) -> Result<(Store, State), StoreError> {
    let mut failed = 0;
    loop {
        let mut store = connect(url).await?;
        let lost = match read(&mut store).await {
            Ok(state) => return Ok((store, state)),
            Err(error) if error.lost_the_connection() => error,
            Err(error) => return Err(error),
        };
        drop(store);
        let wait = retry_after(failed);
        crate::diag(format_args!(
            "the boot begins again in {} s: {lost}",
            wait.as_secs()
        ));
        tokio::time::sleep(wait).await;
        failed = failed.saturating_add(1);
    }
}

/// Migrates and reads the state. Both wait for a lock as long as it takes, and end
/// when no answer can come any more (F8-J25).
async fn read(store: &mut Store) -> Result<State, StoreError> {
    let watch = store.watch();
    watch.over("the migration", migrate(store)).await?;
    store.on_wait(Box::new(|| {
        crate::diag(format_args!(
            "the boot waits until another core's open pass ends"
        ));
    }));
    store.on_fold(Box::new(|events| {
        crate::diag(format_args!(
            "the boot folds the log of {events} events. A long log takes minutes"
        ));
    }));
    watch
        .over("the read of the state", store.load_state())
        .await
}

/// Migrates the schema, and says when that takes long. `pg_dump` holds a lock on
/// every table, and a migration that alters one waits until it has ended.
pub async fn migrate(store: &mut Store) -> Result<(), StoreError> {
    let mut migrating = std::pin::pin!(store.migrate());
    if let Ok(done) = tokio::time::timeout(SAY_AFTER, &mut migrating).await {
        return done;
    }
    crate::diag(format_args!(
        "the boot waits in the migration of the schema: a dump or another core can hold a lock"
    ));
    migrating.await
}

/// Connects to Postgres, and waits for it without a limit (F8-J2): a core that
/// exited here would reach the start limit of its supervisor within minutes,
/// and stay down after an outage. It waits the same way for another core that
/// holds the database (F8-J19).
///
/// # Errors
///
/// What no wait ends (F8-J16): [`StoreError::refuses_the_connection`].
pub async fn connect(url: &str) -> Result<Store, StoreError> {
    let mut failed = 0;
    loop {
        let tried = tokio::time::timeout(ANSWER_WITHIN, Store::connect_as_core(url)).await;
        let why = match tried {
            Ok(Ok(store)) => return Ok(store),
            Ok(Err(error)) if error.refuses_the_connection() => return Err(error),
            Ok(Err(error)) => error.to_string(),
            Err(_) => format!("no answer in {} s", ANSWER_WITHIN.as_secs()),
        };
        let wait = retry_after(failed);
        crate::diag(format_args!(
            "the boot waits for Postgres, and tries again in {} s: {why}",
            wait.as_secs()
        ));
        tokio::time::sleep(wait).await;
        failed = failed.saturating_add(1);
    }
}

/// `factory-core forget-projection` (F8-J12). It does not wait for the end of a core: a
/// person stops it first.
///
/// # Errors
///
/// While a core holds the database, when no core could boot afterwards, and when
/// Postgres does not answer.
pub async fn forget_projection(url: &str) -> Result<(), crate::Error> {
    let tried = tokio::time::timeout(ANSWER_WITHIN, Store::connect_as_core(url)).await;
    let mut store = tried
        .map_err(|_| {
            let secs = ANSWER_WITHIN.as_secs();
            format!("nothing is deleted: Postgres gives no answer in {secs} s")
        })?
        .map_err(|error| format!("nothing is deleted: {error}"))?;
    store.on_fold(Box::new(|events| {
        crate::diag(format_args!(
            "first it folds the log of {events} events, as the next boot will. A long log takes \
             minutes"
        ));
    }));
    let (forgotten, last) = store.forget_projections(ANSWER_WITHIN).await?;
    for (name, seq) in &forgotten {
        crate::say(&format!("deleted {name}, the state at event {seq}"));
    }
    if forgotten.is_empty() {
        crate::say("no state was stored");
    }
    crate::say(&format!(
        "the log is as it was and ends at event {last}. The next boot folds all of it"
    ));
    Ok(())
}

/// The boots that `core status` lists, the newest first.
pub(crate) fn recent(state: &State) -> Vec<pb::BootStatus> {
    let newest_first = state.boots.iter().rev();
    newest_first
        .map(|boot| pb::BootStatus {
            at: utc(boot.at),
            core_version: boot.core_version.clone(),
            rules_version: boot.rules_version,
            down_for: boot.down_for.map_or_else(String::new, lasted),
        })
        .collect()
}

/// A time that passed, to the minute once it is a minute.
fn lasted(span: Span) -> String {
    let secs = span.0 / 1_000;
    let (hours, mins) = (secs / 3_600, secs / 60 % 60);
    match (hours, mins) {
        (0, 0) => format!("{secs} s"),
        (0, mins) => format!("{mins} min"),
        (hours, mins) => format!("{hours} h {mins} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_that_passed_has_minutes_once_it_is_a_minute() {
        let mins = 60_000;
        let shown = [0, 999, 59_999, mins, 59 * mins, 60 * mins, 1_501 * mins + 1];
        assert_eq!(
            shown.map(|ms| lasted(Span(ms))),
            [
                "0 s",
                "0 s",
                "59 s",
                "1 min",
                "59 min",
                "1 h 0 min",
                "25 h 1 min"
            ]
        );
    }
}
