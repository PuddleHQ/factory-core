//! What the core does with the edge of a row whose task ended without doing
//! the work (flow 4 §2): it moves, it is removed, or it is an alert.

use super::{Batch, redesign};
use crate::edges::EdgeState;
use crate::event::EventBody;
use crate::ids::{GoalId, TaskId};
use crate::model::{Alert, AlertKind, DepCause, DropReason, LandingState, Subject, TaskState};
use crate::payload::TaskDepChanged;
use crate::state::{LandingRecord, State, Task};
use std::collections::BTreeSet;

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

/// Moves every edge that goes to the same tasks, by one step. A chain of successors
/// takes a batch for each step.
///
/// A row does not get an edge to a task that waits for it: neither would ever start.
/// After a redesign it still waits for the other rows of the option.
///
/// One search of the graph for each target serves the batch. A target that waits for a
/// row waits from then on for what that row got.
pub(crate) fn moves(state: &State) -> Batch {
    let mut moving = edges(state)
        .filter_map(|(row, dep, edge)| match edge {
            EdgeState::Moves { to, cause } => Some((row, dep, to, cause)),
            EdgeState::Met | EdgeState::Waiting | EdgeState::Lost => None,
        })
        .peekable();
    let Some(targets) = moving.peek().map(|(_, _, to, _)| to.clone()) else {
        return Batch::new();
    };
    let ahead = targets.iter().map(|to| (*to, state.waits_for(*to)));
    let mut ahead: Vec<(TaskId, BTreeSet<TaskId>)> = ahead.collect();
    moving
        .filter(|(_, _, to, _)| *to == targets)
        .map(|(task_id, dep, _, cause)| {
            let (behind, free): (Vec<_>, Vec<_>) =
                ahead.iter_mut().partition(|(_, it)| it.contains(&task_id));
            let to: Vec<TaskId> = free.iter().map(|(to, _)| *to).collect();
            let got: BTreeSet<TaskId> =
                free.iter().flat_map(|(_, it)| it.iter().copied()).collect();
            for (_, waits_for) in behind {
                waits_for.extend(&got);
            }
            let cause = if to.is_empty() {
                DepCause::Cycle
            } else {
                cause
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

/// Why nobody does the work of `dep`, which `row` waits for.
fn why_lost(state: &State, row: TaskId, dep: TaskId) -> String {
    let nobody = "and no task does its work";
    if let Some(option) = state.replaced_in_words(dep) {
        return format!("{dep} was for {option}, {nobody}");
    }
    let Some((task, goal_id)) = state.tasks.get(&dep).and_then(dropped_with_its_goal) else {
        return format!("{dep} ended, {nobody}");
    };
    let gone = format!("{dep} was dropped with its goal {goal_id}, which was withdrawn");
    // GitHub can merge a pull request before it hears of the close.
    let mut prs = redesign::prs(state, task);
    let merged = prs.find(|record| record.state == LandingState::Merged);
    match merged {
        Some(LandingRecord { pr, .. }) => format!(
            "{gone}, but {pr} merged with work of it. If {row} needs no more than that, `core task \
             remove-dep {row} {dep}` lets it go on"
        ),
        None => format!("{gone}, {nobody}"),
    }
}

fn dropped_with_its_goal(task: &Task) -> Option<(&Task, GoalId)> {
    let TaskState::Dropped {
        reason: DropReason::GoalWithdrawn { goal_id },
    } = task.state
    else {
        return None;
    };
    Some((task, goal_id))
}

/// One alert for each lost edge. The core does not remove the edge: only a
/// person knows whether the row still needs the work.
pub(super) fn alerts(state: &State) -> impl Iterator<Item = Alert> + '_ {
    edges(state)
        .filter(|(_, _, edge)| *edge == EdgeState::Lost)
        .map(|(task_id, dep, _)| Alert {
            kind: AlertKind::DepDropped,
            subject: Subject::Task { task_id },
            detail: why_lost(state, task_id, dep),
        })
}
