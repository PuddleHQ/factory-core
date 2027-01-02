//! `factory-core forget-projection` (F8-J12): the deletion of the stored states. And the
//! fold of the whole log, which a start after it does.

use crate::{Store, StoreError, events_to, log_seq, restore, schema};
use fc_domain::State;
use fc_domain::replay::fold;
use std::time::Duration;
use tokio_postgres::Transaction;
use tokio_postgres::error::SqlState;

/// Why [`Store::forget_projections`] did not end well.
#[derive(Debug, thiserror::Error)]
pub enum ForgetError {
    #[error("nothing is deleted: {0}")]
    Kept(#[from] StoreError),
    #[error(
        "nothing is deleted: another session of Postgres holds a lock on the log or on the stored \
         state, such as a `psql` with an open transaction. End that session, and run this again"
    )]
    Locked,
    #[error(
        "nobody knows whether the stored state is deleted, because the answer to the commit did \
         not come: {0}. Run this again: a second time does no harm"
    )]
    Unknown(StoreError),
}

/// Called with the number of events before the store folds the whole log. A long one
/// takes minutes, and a person must not take that for a fault.
pub type OnFold = Box<dyn Fn(u64) + Send + Sync>;

/// The state that the log makes, which ends at `log_seq`.
pub(crate) async fn folded(
    tx: &Transaction<'_>,
    log_seq: u64,
    on_fold: Option<&OnFold>,
) -> Result<State, StoreError> {
    if let Some(on_fold) = on_fold
        && log_seq > 0
    {
        on_fold(log_seq);
    }
    Ok(fold(&events_to(tx, u64::MAX).await?))
}

impl Store {
    /// Runs `hook` before the store folds the whole log.
    pub fn on_fold(&mut self, hook: OnFold) {
        self.on_fold = Some(hook);
    }

    /// Deletes every stored state, so that the next start folds the log, whatever its
    /// version is. Only on a store of [`Store::connect_as_core`]: a core that runs would
    /// write its state back at its next pass. Returns the name of each and the event at
    /// which it stood, as the row has it, and the last event of the log.
    ///
    /// It deletes nothing where no core could start afterwards: it refuses what
    /// [`Store::migrate`] refuses, and folds the log once. It waits for a lock of
    /// another session for `wait` at most, and for everything else as long as an answer
    /// can come (F8-J25).
    pub async fn forget_projections(
        &mut self,
        wait: Duration,
    ) -> Result<(Vec<(String, i64)>, u64), ForgetError> {
        let watch = self.watch();
        let deleted = async {
            let tx = self.client.transaction().await?;
            let forgotten = forget(&tx, wait, self.on_fold.as_ref()).await?;
            Ok((tx, forgotten))
        };
        let deleted = watch.over("the deletion", deleted).await;
        if let Err(StoreError::Postgres(why)) = &deleted
            && why.code() == Some(&SqlState::LOCK_NOT_AVAILABLE)
        {
            return Err(ForgetError::Locked);
        }
        let (tx, forgotten) = deleted?;
        let committed = async { Ok(tx.commit().await?) };
        let committed = watch.over("the commit", committed).await;
        committed.map_err(ForgetError::Unknown)?;
        Ok(forgotten)
    }
}

async fn forget(
    tx: &Transaction<'_>,
    wait: Duration,
    on_fold: Option<&OnFold>,
) -> Result<(Vec<(String, i64)>, u64), StoreError> {
    let limit = format!("set local lock_timeout = {}", wait.as_millis());
    tx.batch_execute(&limit).await?;
    let last = log_seq(tx).await?;
    restore::refuse_a_restored(tx).await?;
    schema::applied(tx).await?;
    folded(tx, last, on_fold).await?;
    let rows = tx
        .query("delete from projection returning name, seq", &[])
        .await?;
    let forgotten = rows.iter().map(|row| (row.get(0), row.get(1))).collect();
    Ok((forgotten, last))
}
