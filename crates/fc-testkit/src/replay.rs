//! The replay check every integration test ends with (ARCHITECTURE.md, "Tests
//! that are the definition of done", 2).

use fc_domain::replay::{ReplayError, replay};
use fc_domain::{Event, State};
use fc_store::{Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum ReplayCheckError {
    #[error("replay: {0}")]
    Replay(#[from] ReplayError),
    #[error("the stored projection differs from the state the events rebuild")]
    ProjectionDiverged {
        stored: Box<State>,
        rebuilt: Box<State>,
    },
    #[error("the log has events and no projection is stored")]
    NoProjection,
    #[error("the projection stands at event {projection_seq}, the log ends at {log_seq}")]
    ProjectionBehind { projection_seq: u64, log_seq: u64 },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Refolds the inputs of `events`, recomputes every decision, and compares
/// them with the recorded decisions and the result with `projection`, the
/// stored state.
pub fn replay_check(events: &[Event], projection: &State) -> Result<(), ReplayCheckError> {
    let rebuilt = replay(events)?;
    if rebuilt != *projection {
        return Err(ReplayCheckError::ProjectionDiverged {
            stored: Box::new(projection.clone()),
            rebuilt: Box::new(rebuilt),
        });
    }
    Ok(())
}

/// [`replay_check`] on what a store holds: its events against its projection.
pub async fn replay_check_store(store: &Store) -> Result<(), ReplayCheckError> {
    let events = store.load_events().await?;
    let log_seq = events.last().map_or(0, |event| event.seq);
    match store.load_projection().await? {
        Some((seq, _)) if seq != log_seq => Err(ReplayCheckError::ProjectionBehind {
            projection_seq: seq,
            log_seq,
        }),
        Some((_, projection)) => replay_check(&events, &projection),
        None if events.is_empty() => Ok(()),
        None => Err(ReplayCheckError::NoProjection),
    }
}
