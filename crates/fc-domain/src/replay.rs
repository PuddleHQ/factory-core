//! Replay: refold the inputs, recompute every decision, and compare with
//! what was recorded (F5-J28). A mismatch is a failed replay.

use crate::decide::{Unsettled, step};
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
    /// The pass of an input does not settle, so the log cannot be one this
    /// code recorded: it records `input.refused` in such an input's place.
    Unsettled {
        input_seq: u64,
        unsettled: Unsettled,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gap {
                expected_seq,
                found_seq,
            } => {
                write!(f, "expected event {expected_seq}, found {found_seq}")
            }
            Self::DecisionBeforeInput { seq } => {
                write!(f, "event {seq} is a decision with no input before it")
            }
            Self::Diverged {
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
            Self::Unsettled {
                input_seq,
                unsettled,
            } => write!(f, "input {input_seq}: {unsettled}"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Rebuilds the state from the log, checking that every recorded decision is
/// the one the rules make. Returns the rebuilt state.
pub fn replay(events: &[Event]) -> Result<State, ReplayError> {
    replay_with(step, events)
}

type Step = fn(&mut State, &EventBody) -> Result<Vec<EventBody>, Unsettled>;

fn replay_with(step: Step, events: &[Event]) -> Result<State, ReplayError> {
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
        let recomputed =
            step(&mut state, &input.body).map_err(|unsettled| ReplayError::Unsettled {
                input_seq: input.seq,
                unsettled,
            })?;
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
#[must_use]
pub fn fold(events: &[Event]) -> State {
    let mut state = State::default();
    for event in events {
        state.apply(event);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{Actor, Timestamp};
    use crate::payload::{TickClock, TickTrigger};

    fn never_settles(_: &mut State, _: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
        Err(Unsettled {
            firing: "alert.raised",
        })
    }

    #[test]
    fn a_log_with_an_input_whose_pass_does_not_settle_fails_the_replay() {
        let tick = Event {
            seq: 1,
            recorded_at: Timestamp(0),
            actor: Actor::Core,
            idem_key: None,
            body: EventBody::TickClock(TickClock {
                tick_no: 1,
                now: Timestamp(0),
                trigger: TickTrigger::Periodic,
            }),
        };

        let error = replay_with(never_settles, &[tick]).unwrap_err();

        assert_eq!(
            error,
            ReplayError::Unsettled {
                input_seq: 1,
                unsettled: Unsettled {
                    firing: "alert.raised"
                },
            }
        );
        assert_eq!(
            error.to_string(),
            "input 1: the pass did not settle in 10000 decisions: alert.raised keeps firing"
        );
    }
}
