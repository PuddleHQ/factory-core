//! The core's one function: decisions from state.

use crate::event::EventBody;
use crate::rules::{RULES, Rule};
use crate::state::State;

/// A pass that would not settle is a rule that keeps firing on its own
/// output. No real pass comes near this many decisions, so reaching the
/// limit is a defect in a rule: the pass panics, in every build, and
/// nothing of it is recorded.
const MAX_DECISIONS: usize = 10_000;

/// Applies rule batches to `state` until no rule has anything to add, and
/// returns every decision in order.
fn settle(state: &mut State) -> Vec<EventBody> {
    settle_with(RULES, state)
}

fn settle_with(rules: &[Rule], state: &mut State) -> Vec<EventBody> {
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
        assert!(
            decisions.len() <= MAX_DECISIONS,
            "decide did not reach a fixpoint: {} keeps firing",
            decisions.last().map_or("a rule", EventBody::type_name)
        );
    }
    decisions
}

/// The decisions for the state as it stands. It reaches a fixpoint: on the
/// state with these decisions applied, it returns nothing.
///
/// Pure: no IO, no clock, no randomness. Time is `state.now`, and ids come
/// from the state's sequence and counters.
#[must_use]
pub fn decide(state: &State) -> Vec<EventBody> {
    settle(&mut state.clone())
}

/// One pass of the core: folds `input` as the next event, decides, and folds
/// the decisions. Returns the decisions, to append with the input in one
/// transaction.
///
/// The writer records a `tick.clock` before every input but `core.booted`,
/// so `state.now` is the time of the pass.
pub fn step(state: &mut State, input: &EventBody) -> Vec<EventBody> {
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

        let decisions = settle_with(&[tick_up_to_the_limit], &mut state);

        assert_eq!(decisions.len(), MAX_DECISIONS);
        assert_eq!(state.tick_no, u64::try_from(MAX_DECISIONS).unwrap());
    }

    #[test]
    #[should_panic(expected = "decide did not reach a fixpoint: tick.clock keeps firing")]
    fn a_rule_that_keeps_firing_panics_the_pass() {
        settle_with(&[tick_for_ever], &mut State::default());
    }
}
