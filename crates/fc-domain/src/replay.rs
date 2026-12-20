//! Replay: refold the inputs, recompute every decision, and compare with
//! what was recorded (F5-J28). A mismatch is a failed replay.

use crate::decide::step;
use crate::event::{Event, EventBody, Kind};
use crate::state::State;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    /// The log does not start at 1 or skips a number.
    Gap { expected_seq: u64, found_seq: u64 },
    /// A decision is recorded where the rules decide nothing, at the start
    /// of the log.
    DecisionBeforeInput { seq: u64 },
    /// The decisions recomputed for an input differ from the recorded ones.
    Diverged {
        input_seq: u64,
        recorded: Vec<EventBody>,
        recomputed: Vec<EventBody>,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::Gap {
                expected_seq,
                found_seq,
            } => {
                write!(f, "expected event {expected_seq}, found {found_seq}")
            }
            ReplayError::DecisionBeforeInput { seq } => {
                write!(f, "event {seq} is a decision with no input before it")
            }
            ReplayError::Diverged {
                input_seq,
                recorded,
                recomputed,
            } => {
                let names = |events: &[EventBody]| {
                    events
                        .iter()
                        .map(EventBody::type_name)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                write!(
                    f,
                    "the decisions after input {input_seq} diverge: recorded [{}], recomputed [{}]",
                    names(recorded),
                    names(recomputed)
                )
            }
        }
    }
}

impl std::error::Error for ReplayError {}

/// Rebuilds the state from the log, checking that every recorded decision is
/// the one the rules make. Returns the rebuilt state.
pub fn replay(events: &[Event]) -> Result<State, ReplayError> {
    let mut state = State::default();
    let mut rest = events;
    while let Some((input, after)) = rest.split_first() {
        if input.seq != state.last_seq + 1 {
            return Err(ReplayError::Gap {
                expected_seq: state.last_seq + 1,
                found_seq: input.seq,
            });
        }
        if input.body.kind() == Kind::Decision {
            return Err(ReplayError::DecisionBeforeInput { seq: input.seq });
        }
        let decided = after
            .iter()
            .take_while(|e| e.body.kind() == Kind::Decision)
            .count();
        let (recorded, next) = after.split_at(decided);
        let recorded: Vec<EventBody> = recorded.iter().map(|e| e.body.clone()).collect();
        let recomputed = step(&mut state, &input.body);
        if recomputed != recorded {
            return Err(ReplayError::Diverged {
                input_seq: input.seq,
                recorded,
                recomputed,
            });
        }
        rest = next;
    }
    Ok(state)
}

/// Rebuilds the state by folding every event as recorded, decisions
/// included. This is how a projection is rebuilt; it checks nothing.
pub fn fold(events: &[Event]) -> State {
    let mut state = State::default();
    for event in events {
        state.apply(event);
    }
    state
}
