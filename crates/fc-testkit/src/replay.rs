//! The replay check every integration test ends with (ARCHITECTURE.md, "Tests
//! that are the definition of done", 2).

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::replay::{Outcome, replay};
use fc_domain::{Event, Kind, State};
use fc_store::{Store, StoreError};

/// Why the stored projection is not the state its log rebuilds.
#[derive(Debug, thiserror::Error)]
pub enum ProjectionError {
    #[error("the stored projection differs from the state the events rebuild")]
    Differs {
        stored: Box<State>,
        rebuilt: Box<State>,
    },
    #[error("the log has events and no projection is stored")]
    Missing,
    #[error("the projection stands at event {projection_seq}, the log ends at {log_seq}")]
    Behind { projection_seq: u64, log_seq: u64 },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Compares the stored projection with `rebuilt`, the state that `events`,
/// the whole log of the store, rebuild. An empty store needs none.
pub async fn check_projection(
    store: &Store,
    events: &[Event],
    rebuilt: &State,
) -> Result<(), ProjectionError> {
    let log_seq = events.last().map_or(0, |event| event.seq);
    match store.load_projection().await? {
        Some((projection_seq, _)) if projection_seq != log_seq => Err(ProjectionError::Behind {
            projection_seq,
            log_seq,
        }),
        Some((_, stored)) if stored != *rebuilt => Err(ProjectionError::Differs {
            stored: Box::new(stored),
            rebuilt: Box::new(rebuilt.clone()),
        }),
        Some(_) => Ok(()),
        None if events.is_empty() => Ok(()),
        None => Err(ProjectionError::Missing),
    }
}

/// Asserts that the replay recomputes every input of the store and rebuilds
/// its projection. The current rules decided a test's whole log, so nothing
/// is folded.
pub async fn assert_replays(store: &Store) {
    let events = store.load_events().await.expect("the events load");
    let replayed = replay(&events);
    let inputs = events.iter().filter(|e| e.body.kind() == Kind::Input);
    assert_eq!(
        (replayed.outcome, replayed.recomputed, replayed.folded),
        (Outcome::Passed, inputs.count() as u64, vec![])
    );
    check_projection(store, &events, &replayed.state)
        .await
        .expect("the projection is the state the events rebuild");
}
