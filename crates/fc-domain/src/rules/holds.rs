//! The holds of decisions (flow 2 §2): a decision that waits for a task first. Each
//! hold is tested again on every pass, because the task can end, hand its work on or
//! come to wait for the decision itself.

use super::{Batch, carry};
use crate::decision::{
    Decision, DecisionState, DecisionSubject, HeldFor, HoldCause, ReleaseOutcome,
};
use crate::edges::EdgeState;
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Footprint, TaskKind, TaskSource, Until};
use crate::payload::{DecisionHeld, DecisionReleased, TaskCreated};
use crate::state::State;

/// The next step of the first decision whose hold begins, moves or ends now.
pub(crate) fn step(state: &State) -> Batch {
    let mut decisions = state.decisions.values();
    let step =
        decisions.find_map(|decision| begin(state, decision).or_else(|| go_on(state, decision)));
    step.unwrap_or_default()
}

/// Begins the hold that a person asked for. That of a question begins with its first
/// draft.
fn begin(state: &State, decision: &Decision) -> Option<Batch> {
    let why = &decision.hold_to_begin()?.why;
    let row = match why {
        HeldFor::Steer { proposal, .. } => Some(research(state, decision, proposal)),
        HeldFor::Question | HeldFor::Defer { .. } => None,
    };
    let (until, cause) = match why {
        HeldFor::Defer { until, .. } => (Some(*until), HoldCause::Deferred),
        HeldFor::Question | HeldFor::Steer { .. } => {
            (row.as_ref().map(|row| row.task_id), HoldCause::Steered)
        }
    };
    let held = held(decision, until?, cause);
    Some(
        row.map(EventBody::TaskCreated)
            .into_iter()
            .chain([held])
            .collect(),
    )
}

/// Moves or ends the hold when its task ended or waits for the decision itself.
fn go_on(state: &State, decision: &Decision) -> Option<Batch> {
    let DecisionState::Held { until } = decision.state else {
        return None;
    };
    let waits_for_it = |task_id| state.waits_for_decision(task_id, &decision.asked.decision_id);
    let released = |outcome| {
        EventBody::DecisionReleased(DecisionReleased {
            decision_id: decision.asked.decision_id.clone(),
            trigger: until,
            outcome,
        })
    };
    let Some(last) = state.last_successor(until) else {
        return Some(vec![released(ReleaseOutcome::RulingReplaced)]);
    };
    let next = match state.edge_state(until, Until::Done) {
        EdgeState::Met => released(ReleaseOutcome::Done),
        EdgeState::Lost => released(ReleaseOutcome::Dropped),
        EdgeState::Moves { .. } if waits_for_it(last) => released(ReleaseOutcome::Cycle),
        // The last one of a chain, so that a long chain costs one step.
        EdgeState::Moves { .. } => held(decision, last, HoldCause::TriggerMoved),
        EdgeState::Waiting if waits_for_it(until) => released(ReleaseOutcome::Cycle),
        EdgeState::Waiting => return None,
    };
    Some(vec![next])
}

pub(super) fn held(decision: &Decision, until: TaskId, cause: HoldCause) -> EventBody {
    EventBody::DecisionHeld(DecisionHeld {
        decision_id: decision.asked.decision_id.clone(),
        until,
        cause,
    })
}

/// The row that looks into what a person proposed (flow 2 §8). It never needs the
/// decision that it serves, and any host can read a repo.
fn research(state: &State, decision: &Decision, proposal: &str) -> TaskCreated {
    let id = &decision.asked.decision_id;
    let subject = decision.asked.subject.as_ref();
    let subject = subject.and_then(|DecisionSubject::Task { task_id }| state.tasks.get(task_id));
    TaskCreated {
        task_id: state.next_task_id(),
        repo: decision.asked.repo.clone(),
        title: format!("Look into a proposal for decision {id}"),
        text: format!(
            "Decision {id} is open. A person proposes something that it does not offer, or doubts \
             what it says. Find out whether the proposal is possible in this repo, what it would \
             take, what follows from it for the user, and what speaks against it. A new draft of \
             {id} is then written from what you find.\n\nThe proposal:\n\n{proposal}"
        ),
        kind: TaskKind::Research,
        // No goal is open before goals are built, so this is the lane of the subject.
        goal: subject.and_then(|subject| subject.goal.clone()),
        priority: carry::priority(state, decision, subject),
        footprint: Footprint::default(),
        required_tags: [].into(),
        deps: vec![],
        needs: vec![],
        source: TaskSource::Steer {
            decision_id: id.clone(),
        },
        fix_of: None,
        rulings: vec![],
    }
}
