//! The core's one function: decisions from state.

use crate::event::EventBody;
use crate::knobs;
use crate::model::AlertKind;
use crate::payload::DecisionDefaulted;
use crate::rules::{RULES, Rule, gate};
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

/// The defaults of a pass, so that the last one can be taken back.
struct Defaults {
    /// The state before the first of them, and how many decisions the pass had then.
    /// One state, however many there are: the one before another default is this one
    /// with the decisions since.
    before: State,
    decided: usize,
    /// Each, and where it stands among the decisions of the pass.
    applied: Vec<(usize, DecisionDefaulted)>,
}

impl Defaults {
    /// Takes the last default back, with all that came after it but the alerts on
    /// defaults that were taken back before. Without them the gate would try each of
    /// those again, and n defaults would fill the pass 2^n times. Returns that default.
    fn take_back(
        &mut self,
        state: &mut State,
        decisions: &mut Vec<EventBody>,
    ) -> Option<DecisionDefaulted> {
        let (at, default) = self.applied.pop()?;
        let after = decisions.split_off(at);
        decisions.extend(after.into_iter().filter(is_on_a_default_taken_back));
        *state = self.before.clone();
        for body in decisions.iter().skip(self.decided) {
            state.apply_next(body);
        }
        Some(default)
    }
}

fn is_on_a_default_taken_back(body: &EventBody) -> bool {
    matches!(body, EventBody::AlertRaised(alert) if alert.kind == AlertKind::DecisionDefaultTooLarge)
}

/// Applies rule batches to `state` until no rule has anything to add, and
/// returns every decision in order.
///
/// A pass that grows too large with a default goes on without it, and an alert
/// says so: no person chose the default, so nothing else of the pass may be lost
/// for it (F2-J94). The alert comes on top of the limit, for the same reason.
///
/// A default that was taken back does not apply again in the pass. So with n
/// decisions in `state`, the pass is filled at most n + 1 times.
fn settle(
    rules: &[Rule],
    state: &mut State,
    defaults_apply: bool,
) -> Result<Vec<EventBody>, Unsettled> {
    let mut decisions = Vec::new();
    let mut defaults: Option<Defaults> = None;
    let has_effect = |batch: &Vec<EventBody>| match &batch[..] {
        [] => false,
        [EventBody::DecisionDefaulted(_)] => defaults_apply,
        _ => true,
    };
    let mut firing = "a rule";
    for taken_back in 0..=state.decisions.len() {
        while decisions.len() <= MAX_DECISIONS + taken_back {
            let mut batches = rules.iter().map(|rule| rule(state));
            let Some(batch) = batches.find(has_effect) else {
                return Ok(decisions);
            };
            if let [EventBody::DecisionDefaulted(default)] = &batch[..] {
                let defaults = defaults.get_or_insert_with(|| Defaults {
                    before: state.clone(),
                    decided: decisions.len(),
                    applied: Vec::new(),
                });
                defaults.applied.push((decisions.len(), default.clone()));
            }
            for body in &batch {
                state.apply_next(body);
            }
            decisions.extend(batch);
        }
        firing = decisions.last().map_or(firing, EventBody::type_name);
        let last = defaults.as_mut();
        let last = last.and_then(|defaults| defaults.take_back(state, &mut decisions));
        let Some(default) = last else {
            break;
        };
        let too_large = gate::too_large(state, &default, MAX_DECISIONS, firing);
        let too_large = EventBody::AlertRaised(too_large);
        state.apply_next(&too_large);
        decisions.push(too_large);
    }
    Err(Unsettled { firing })
}

/// The decisions for the state as it stands. It reaches a fixpoint: on the
/// state with these decisions applied, it returns nothing.
///
/// Pure: no IO, no clock, no randomness. Time is `state.now`, and ids come
/// from the state's sequence and counters.
pub fn decide(state: &State) -> Result<Vec<EventBody>, Unsettled> {
    decide_with(state, knobs::DEFAULTS_APPLY)
}

/// [`decide()`], with the default gate open or held whatever `DEFAULTS_APPLY`
/// says. So a test of what a default does needs no change when that changes
/// (F2-J93).
pub fn decide_with(state: &State, defaults_apply: bool) -> Result<Vec<EventBody>, Unsettled> {
    settle(RULES, &mut state.clone(), defaults_apply)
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
    step_with(state, input, knobs::DEFAULTS_APPLY)
}

/// [`step`], as [`decide_with`] is [`decide()`].
pub fn step_with(
    state: &mut State,
    input: &EventBody,
    defaults_apply: bool,
) -> Result<Vec<EventBody>, Unsettled> {
    state.apply_next(input);
    settle(RULES, state, defaults_apply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Timestamp;
    use crate::model::Subject;
    use crate::payload::{TickClock, TickTrigger};
    use crate::rules::carry;
    use std::cell::Cell;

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

        let decisions = settle(&[tick_up_to_the_limit], &mut state, true).unwrap();

        assert_eq!(decisions.len(), MAX_DECISIONS);
        assert_eq!(state.tick_no, u64::try_from(MAX_DECISIONS).unwrap());
    }

    #[test]
    fn a_rule_that_keeps_firing_ends_the_pass_as_unsettled() {
        let unsettled = settle(&[tick_for_ever], &mut State::default(), true).unwrap_err();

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

    /// As `tick_up_to_the_limit`, and leaves room for one more decision.
    fn tick_to_one_below(state: &State) -> Vec<EventBody> {
        if state.tick_no + 1 >= u64::try_from(MAX_DECISIONS).unwrap() {
            return vec![];
        }
        tick_for_ever(state)
    }

    /// The default has room, and what carries it has not.
    #[test]
    fn a_default_that_makes_the_pass_too_large_is_taken_back_with_all_after_it() {
        let mut state = gate::tests::with_a_default_to_apply();
        let before = state.decisions.clone();
        let rules: &[Rule] = &[tick_to_one_below, gate::defaults, carry::rulings];

        let decisions = settle(rules, &mut state, true).unwrap();

        assert_eq!(decisions.len(), MAX_DECISIONS);
        assert_eq!(decisions[MAX_DECISIONS - 2].type_name(), "tick.clock");
        assert_eq!(decisions[MAX_DECISIONS - 1].type_name(), "alert.raised");
        assert_eq!(state.decisions, before);
        let told: Vec<AlertKind> = state.alerts.iter().map(|alert| alert.kind).collect();
        assert_eq!(told, [AlertKind::DecisionDefaultTooLarge]);
        let last = "more than 10000 things at once, the last one a `decision.carried`. D-1 is";
        assert!(state.alerts[0].detail.contains(last), "{:?}", state.alerts);
    }

    /// D-1 and D-2 have room, and each of the others brings more than is left. So the
    /// last default is taken back three times, and the state is that of the decisions
    /// that stand.
    #[test]
    fn each_default_that_is_too_large_is_taken_back_and_the_others_stand() {
        let mut state = State::default();
        for no in 1..=5 {
            gate::tests::add_a_default_to_apply(&mut state, &format!("D-{no}"));
        }
        let before = state.clone();
        // One tick for a small default, and as many as fill the pass for a large one.
        let ticks_after_a_default = |state: &State| {
            let applied = |id: &str| state.decisions[&id.into()].ruling.is_some();
            let is_large = ["D-3", "D-4", "D-5"].into_iter().any(applied);
            let small = ["D-1", "D-2"].into_iter().filter(|id| applied(id)).count();
            if is_large || state.tick_no < u64::try_from(small).unwrap() {
                return tick_for_ever(state);
            }
            vec![]
        };
        let rules: &[Rule] = &[ticks_after_a_default, gate::defaults, carry::rulings];

        let decisions = settle(rules, &mut state, true).unwrap();

        let of_one = ["decision.defaulted", "tick.clock", "decision.carried"];
        let too_large = ["alert.raised"; 3];
        let made: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
        assert_eq!(made, [&of_one[..], &of_one, &too_large].concat());
        let mut folded = before;
        for body in &decisions {
            folded.apply_next(body);
        }
        assert_eq!(state, folded);
        let subjects = state.alerts.iter().map(|alert| alert.subject.clone());
        let subjects: Vec<Subject> = subjects.collect();
        let of = |id: &str| Subject::Decision {
            decision_id: id.into(),
        };
        assert_eq!(subjects, [of("D-3"), of("D-4"), of("D-5")]);
    }

    thread_local! {
        static FILLED: Cell<u32> = const { Cell::new(0) };
    }

    /// Keeps firing while any default is in force, and counts how often it begins.
    fn tick_beside_a_default(state: &State) -> Vec<EventBody> {
        if state.decisions.values().all(|d| d.ruling.is_none()) {
            return vec![];
        }
        if state.tick_no == 0 {
            FILLED.set(FILLED.get() + 1);
            assert!(FILLED.get() <= 12, "a default is taken back twice");
        }
        tick_for_ever(state)
    }

    /// Each of twelve defaults is taken back, and each once: the first ones do not
    /// bring back those that were refused after them. If they did, the pass would be
    /// filled 4,095 times.
    #[test]
    fn a_pass_takes_each_default_back_at_most_once() {
        let mut state = State::default();
        for no in 1..=12 {
            gate::tests::add_a_default_to_apply(&mut state, &format!("D-{no}"));
        }
        let mut folded = state.clone();
        let rules: &[Rule] = &[gate::defaults, carry::rulings, tick_beside_a_default];

        let decisions = settle(rules, &mut state, true).unwrap();

        assert_eq!(FILLED.get(), 12);
        let made: Vec<&str> = decisions.iter().map(EventBody::type_name).collect();
        assert_eq!(made, ["alert.raised"; 12]);
        assert_eq!(state.decisions, folded.decisions);
        for decision_id in state.decisions.keys().cloned() {
            let subject = Subject::Decision { decision_id };
            let told = state.alerts.iter().filter(|alert| alert.subject == subject);
            assert_eq!(told.count(), 1, "{subject:?}");
        }
        for body in &decisions {
            folded.apply_next(body);
        }
        assert_eq!(state, folded);
    }

    /// The alerts on the defaults come on top of the limit.
    #[test]
    fn a_pass_that_is_full_without_its_defaults_settles_beside_them() {
        let mut state = State::default();
        for no in 1..=3 {
            gate::tests::add_a_default_to_apply(&mut state, &format!("D-{no}"));
        }

        let decisions = settle(&[tick_up_to_the_limit, gate::defaults], &mut state, true);

        let decisions = decisions.unwrap();
        let (ticks, alerts) = decisions.split_at(MAX_DECISIONS);
        assert!(ticks.iter().all(|body| body.type_name() == "tick.clock"));
        let alerts: Vec<&str> = alerts.iter().map(EventBody::type_name).collect();
        assert_eq!(alerts, ["alert.raised"; 3]);
    }

    #[test]
    fn a_pass_that_does_not_settle_without_its_default_ends_as_unsettled() {
        let mut state = gate::tests::with_a_default_to_apply();

        let unsettled = settle(&[gate::defaults, tick_for_ever], &mut state, true).unwrap_err();

        assert_eq!(unsettled.firing, "tick.clock");
    }
}
