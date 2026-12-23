//! What the core does with the edge of a row whose task ended without doing
//! the work (flow 4 §2): it moves, it is removed, or it is an alert.

use super::Batch;
use crate::edges::EdgeState;
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Alert, AlertKind, DepCause, Subject};
use crate::payload::TaskDepChanged;
use crate::state::State;

/// Every edge of a row that has not started, with its state.
fn edges(state: &State) -> impl Iterator<Item = (TaskId, TaskId, EdgeState)> + '_ {
    state
        .tasks
        .values()
        .filter(|row| row.state.is_unstarted())
        .flat_map(move |row| {
            row.deps
                .iter()
                .map(move |(dep, until)| (row.task_id, *dep, state.edge_state(*dep, *until)))
        })
}

/// Moves every edge that goes to one task, by one step. A chain of successors
/// takes a batch for each step.
///
/// One search of the graph serves the batch. A move of a row that the target
/// does not wait for changes nothing in what the target waits for.
pub(crate) fn moves(state: &State) -> Batch {
    let mut moving = edges(state)
        .filter_map(|(row, dep, edge)| match edge {
            EdgeState::Moves { to, cause } => Some((row, dep, to, cause)),
            EdgeState::Met | EdgeState::Waiting | EdgeState::Lost => None,
        })
        .peekable();
    let Some(&(_, _, target, _)) = moving.peek() else {
        return Batch::new();
    };
    let ahead = state.waits_for(target);
    moving
        .filter(|(_, _, to, _)| *to == target)
        .map(|(task_id, dep, to, cause)| {
            let (to, cause) = if ahead.contains(&task_id) {
                (vec![], DepCause::Cycle)
            } else {
                (vec![to], cause)
            };
            EventBody::TaskDepChanged(TaskDepChanged {
                task_id,
                dep,
                to,
                cause,
            })
        })
        .collect()
}

/// One alert for each lost edge. The core does not remove the edge: only a
/// person knows whether the row still needs the work.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    edges(state)
        .filter(|(_, _, edge)| *edge == EdgeState::Lost)
        .map(|(task_id, dep, _)| Alert {
            kind: AlertKind::DepDropped,
            subject: Subject::Task { task_id },
            detail: format!("{dep} ended, and no task does its work"),
        })
}
