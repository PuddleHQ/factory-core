//! The fold of the events of milestones and goals (flow 11 §11). An event that
//! does not fit the state changes nothing: an id that is taken, a milestone
//! that nobody made.

use crate::goal::{Goal, Milestone, MilestoneState};
use crate::payload::{GoalCreated, MilestoneCreated, MilestoneStateChanged};
use crate::state::State;

impl State {
    pub(super) fn milestone_created(&mut self, e: &MilestoneCreated) {
        let place_of = |id| self.milestones.iter().position(|m| m.milestone_id == id);
        if place_of(e.milestone_id).is_some() {
            return;
        }
        let after = e.after.and_then(place_of);
        let place = after.map_or(self.milestones.len(), |place| place + 1);
        self.milestones.insert(
            place,
            Milestone {
                milestone_id: e.milestone_id,
                name: e.name.clone(),
                proceed: e.proceed,
                state: MilestoneState::Pending,
            },
        );
    }

    pub(super) fn milestone_state_changed(&mut self, e: &MilestoneStateChanged) {
        let mut sequence = self.milestones.iter_mut();
        if let Some(milestone) = sequence.find(|m| m.milestone_id == e.milestone_id) {
            milestone.state = e.to;
        }
    }

    pub(super) fn goal_created(&mut self, e: &GoalCreated) {
        self.goals.entry(e.goal_id).or_insert_with(|| Goal {
            goal_id: e.goal_id,
            name: e.name.clone(),
            repo: e.repo.clone(),
            milestone: e.milestone,
            spec_ids: e.spec_ids.clone(),
            acceptance: e.acceptance.clone(),
            exit_check: e.exit_check.clone(),
            source: e.source.clone(),
        });
    }
}
