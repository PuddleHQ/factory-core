//! An effect on GitHub that keeps failing (F6-J36).

use super::Batch;
use crate::event::EventBody;
use crate::knobs;
use crate::payload::EffectGivenUp;
use crate::state::State;

/// Gives up an effect that GitHub has refused for long enough, by count and
/// by time: a refusal can pass, just after GitHub created what the call
/// names or while GitHub fails. A disarm is never given up (F6-J37).
pub(crate) fn give_up(state: &State) -> Batch {
    state
        .failing_effects
        .iter()
        .find(|failing| {
            !failing.effect.is_disarm()
                && !failing.is_given_up()
                && failing.refusals >= knobs::EFFECT_REFUSALS
                && failing.is_lasting()
        })
        .map(|failing| {
            EventBody::EffectGivenUp(EffectGivenUp {
                effect: failing.effect.clone(),
            })
        })
        .into_iter()
        .collect()
}
