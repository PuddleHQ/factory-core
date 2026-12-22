//! The replay check every integration test ends with (ARCHITECTURE.md, "Tests
//! that are the definition of done", 2).

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::replay::{ReplayCheck, ReplayError, Replayed, replay};
use fc_domain::{Event, Kind, State};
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

/// Replays `events` and compares the state they rebuild with `projection`,
/// the stored state. The result tells how much of the log was recomputed and
/// how much only folded, because older rules decided it (F5-J38). `Ok` with
/// [`ReplayCheck::NotChecked`] is no pass.
pub fn replay_check(events: &[Event], projection: &State) -> Result<Replayed, ReplayCheckError> {
    let replayed = replay(events)?;
    if replayed.state != *projection {
        return Err(ReplayCheckError::ProjectionDiverged {
            stored: Box::new(projection.clone()),
            rebuilt: Box::new(replayed.state),
        });
    }
    Ok(replayed)
}

/// [`replay_check`] on what a store holds: its events against its projection.
pub async fn replay_check_store(store: &Store) -> Result<Replayed, ReplayCheckError> {
    check_events(store, &store.load_events().await?).await
}

async fn check_events(store: &Store, events: &[Event]) -> Result<Replayed, ReplayCheckError> {
    let log_seq = events.last().map_or(0, |event| event.seq);
    match store.load_projection().await? {
        Some((seq, _)) if seq != log_seq => Err(ReplayCheckError::ProjectionBehind {
            projection_seq: seq,
            log_seq,
        }),
        Some((_, projection)) => replay_check(events, &projection),
        None if events.is_empty() => Ok(replay(events)?),
        None => Err(ReplayCheckError::NoProjection),
    }
}

/// Asserts that the replay check passes and recomputed every input of the
/// store. The current rules decided a test's whole log, so nothing is folded.
pub async fn assert_replays(store: &Store) {
    let checked = async {
        let events = store.load_events().await?;
        let replayed = check_events(store, &events).await?;
        Ok::<_, ReplayCheckError>((events, replayed))
    };
    let (events, replayed) = checked.await.expect("the log replays");
    let inputs = events.iter().filter(|e| e.body.kind() == Kind::Input);
    assert_eq!(
        (replayed.folded_to, replayed.check),
        (
            0,
            ReplayCheck::Recomputed {
                inputs: inputs.count() as u64
            }
        )
    );
}
