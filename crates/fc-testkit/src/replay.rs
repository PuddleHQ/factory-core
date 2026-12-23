//! The replay check every integration test ends with (ARCHITECTURE.md, "Tests
//! that are the definition of done", 2).

#![expect(
    clippy::expect_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_domain::replay::{Outcome, replay};
use fc_domain::{Event, Kind, State};
use fc_store::Store;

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
}

/// Compares the stored projection with `rebuilt`, the state that `events`,
/// the whole log of the store, rebuild. An empty store needs none. Read both
/// in one [`fc_store::Snapshot`].
pub fn check_projection(
    projection: Option<(u64, State)>,
    events: &[Event],
    rebuilt: &State,
) -> Result<(), ProjectionError> {
    let log_seq = events.last().map_or(0, |event| event.seq);
    match projection {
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
pub async fn assert_replays(store: &mut Store) {
    let snapshot = store.snapshot().await.expect("the snapshot opens");
    let events = snapshot
        .load_events_to(u64::MAX)
        .await
        .expect("the events load");
    let projection = snapshot
        .load_projection()
        .await
        .expect("the projection loads");
    let replayed = replay(&events);
    let inputs = events.iter().filter(|e| e.body.kind() == Kind::Input);
    assert_eq!(
        (replayed.outcome, replayed.recomputed, replayed.folded),
        (Outcome::Passed, inputs.count() as u64, vec![])
    );
    check_projection(projection, &events, &replayed.state)
        .expect("the projection is the state the events rebuild");
}
