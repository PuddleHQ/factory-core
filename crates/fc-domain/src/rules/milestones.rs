//! The sequence of the milestones (flow 11 §8.1).

use super::Batch;
use crate::event::EventBody;
use crate::goal::MilestoneState;
use crate::payload::MilestoneStateChanged;
use crate::state::State;

/// The first milestone that is not `done` is the current one.
pub(crate) fn start(state: &State) -> Batch {
    let mut sequence = state.milestones.iter();
    let current = sequence.find(|m| m.state != MilestoneState::Done);
    let waits = current.filter(|m| m.state == MilestoneState::Pending);
    waits
        .map(|milestone| {
            EventBody::MilestoneStateChanged(MilestoneStateChanged {
                milestone_id: milestone.milestone_id,
                from: milestone.state,
                to: MilestoneState::Active,
            })
        })
        .into_iter()
        .collect()
}
