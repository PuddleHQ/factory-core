//! The core's one function: decisions from state.

use crate::event::EventBody;
use crate::rules::{RULES, Rule};
use crate::state::State;
use std::fmt;

/// A pass that would not settle is a rule that keeps firing on its own
/// output, or an input that asks for more than one pass may decide. No pass
/// of the skeleton comes near this many decisions.
const MAX_DECISIONS: usize = 10_000;

/// The pass made more than `MAX_DECISIONS` decisions and was stopped. The
/// state it ran on is spent: the caller drops it, records nothing of the
/// pass and refuses the input (`input.refused`, J124).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsettled {
    /// The type of the last decision made.
    pub firing: &'static str,
}

impl fmt::Display for Unsettled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the pass did not settle in {MAX_DECISIONS} decisions: {} keeps firing",
            self.firing
        )
    }
}

impl std::error::Error for Unsettled {}

/// Applies rule batches to `state` until no rule has anything to add, and
/// returns every decision in order.
fn settle(state: &mut State) -> Result<Vec<EventBody>, Unsettled> {
    settle_with(RULES, state)
}

fn settle_with(rules: &[Rule], state: &mut State) -> Result<Vec<EventBody>, Unsettled> {
    let mut decisions = Vec::new();
    while let Some(batch) = rules
        .iter()
        .map(|rule| rule(state))
        .find(|batch| !batch.is_empty())
    {
        for body in &batch {
            state.apply_next(body);
        }
        decisions.extend(batch);
        if decisions.len() > MAX_DECISIONS {
            let firing = decisions.last().map_or("a rule", EventBody::type_name);
            return Err(Unsettled { firing });
        }
    }
    Ok(decisions)
}

/// The decisions for the state as it stands. It reaches a fixpoint: on the
/// state with these decisions applied, it returns nothing.
///
/// Pure: no IO, no clock, no randomness. Time is `state.now`, and ids come
/// from the state's sequence and counters.
pub fn decide(state: &State) -> Result<Vec<EventBody>, Unsettled> {
    settle(&mut state.clone())
}

/// One pass of the core: folds `input` as the next event, decides, and folds
/// the decisions. Returns the decisions, to append with the input in one
/// transaction.
///
/// The writer records a `tick.clock` before every input but `core.booted`
/// and `input.refused`, so `state.now` is the time of the pass.
///
/// No input makes a pass panic. On `Unsettled`, `state` holds part of the
/// pass and must be dropped.
pub fn step(state: &mut State, input: &EventBody) -> Result<Vec<EventBody>, Unsettled> {
    state.apply_next(input);
    settle(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Timestamp;
    use crate::payload::{TickClock, TickTrigger};

    /// Ticks the clock once per batch until `tick_no` reaches `MAX_DECISIONS`.
    fn tick_up_to_the_limit(state: &State) -> Vec<EventBody> {
        if state.tick_no >= u64::try_from(MAX_DECISIONS).unwrap() {
            return vec![];
        }
        vec![EventBody::TickClock(TickClock {
            tick_no: state.tick_no + 1,
            now: Timestamp(0),
            trigger: TickTrigger::Periodic,
        })]
    }

    fn tick_for_ever(state: &State) -> Vec<EventBody> {
        vec![EventBody::TickClock(TickClock {
            tick_no: state.tick_no + 1,
            now: Timestamp(0),
            trigger: TickTrigger::Periodic,
        })]
    }

    #[test]
    fn a_pass_of_exactly_the_limit_settles() {
        let mut state = State::default();

        let decisions = settle_with(&[tick_up_to_the_limit], &mut state).unwrap();

        assert_eq!(decisions.len(), MAX_DECISIONS);
        assert_eq!(state.tick_no, u64::try_from(MAX_DECISIONS).unwrap());
    }

    #[test]
    fn a_rule_that_keeps_firing_ends_the_pass_as_unsettled() {
        let unsettled = settle_with(&[tick_for_ever], &mut State::default()).unwrap_err();

        assert_eq!(
            unsettled,
            Unsettled {
                firing: "tick.clock"
            }
        );
        assert_eq!(
            unsettled.to_string(),
            "the pass did not settle in 10000 decisions: tick.clock keeps firing"
        );
    }
}
