//! The edges between tasks (flow 4 §2): what one waits for, and what becomes
//! of it when the task behind it ends without doing the work.

use crate::ids::TaskId;
use crate::model::{DepCause, DropReason, TaskState, Until};
use crate::state::{LandingRecord, PrIntent, Refused, State, Task};
use std::collections::BTreeSet;

/// Where an edge stands. The waiting filter, the move and the alert all read
/// it from [`State::edge_state`], so an edge that moves or is lost is never
/// met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeState {
    Met,
    Waiting,
    /// Another task does the work now.
    Moves {
        to: TaskId,
        cause: DepCause,
    },
    /// The task ended and nobody does its work. Only a person can end this
    /// wait.
    Lost,
}

/// The task that does the work of an ended one.
fn successor(task: &Task) -> Option<(TaskId, DepCause)> {
    match task.state {
        TaskState::Done { finished_by } => finished_by.map(|to| (to, DepCause::FinishedBy)),
        TaskState::Dropped {
            reason: DropReason::DuplicateOf { task_id },
        } => Some((task_id, DepCause::Duplicate)),
        TaskState::Dropped {
            reason: DropReason::User,
        }
        | TaskState::Queued { .. }
        | TaskState::Running
        | TaskState::Paused { .. }
        | TaskState::Blocked { .. } => None,
    }
}

/// Whether a PR of the task is open, or the core still opens or links one.
fn has_open_pr(state: &State, task: &Task) -> bool {
    let is_open = |pr| state.landing(pr).is_some_and(LandingRecord::is_open);
    let is_opened = |intent: &PrIntent| intent.number.is_some();
    task.pr_to_open().is_some()
        || task.pr_intent.as_ref().is_some_and(is_opened)
        || task.prs.iter().any(is_open)
}

impl State {
    /// The state of an edge to `dep`. It does not look for a cycle: that takes
    /// a search, and only a move can close one.
    pub(crate) fn edge_state(&self, dep: TaskId, until: Until) -> EdgeState {
        let Some(task) = self.tasks.get(&dep) else {
            return EdgeState::Lost;
        };
        if let Some((to, cause)) = successor(task).filter(|(to, _)| self.has_last_successor(*to)) {
            return EdgeState::Moves { to, cause };
        }
        match (&task.state, until) {
            (TaskState::Done { finished_by: None }, Until::Done) => EdgeState::Met,
            // With a `finished_by`, its successors go round.
            (TaskState::Done { .. } | TaskState::Dropped { .. }, Until::Done) => EdgeState::Lost,
            (TaskState::Done { .. } | TaskState::Dropped { .. }, Until::Ended)
                if !has_open_pr(self, task) =>
            {
                EdgeState::Met
            }
            (
                TaskState::Done { .. }
                | TaskState::Dropped { .. }
                | TaskState::Queued { .. }
                | TaskState::Running
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. },
                _,
            ) => EdgeState::Waiting,
        }
    }

    /// Whether the successors from `task_id` on come to an end. They do not
    /// when two tasks were each dropped as a duplicate of the other. An edge
    /// would then move round for ever.
    fn has_last_successor(&self, task_id: TaskId) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = Some(task_id);
        while let Some(at) = next {
            if !seen.insert(at) {
                return false;
            }
            next = self.tasks.get(&at).and_then(successor).map(|(to, _)| to);
        }
        true
    }

    /// Whether `to` is `from`, or one of its successors.
    pub(crate) fn is_followed_by(&self, from: TaskId, to: TaskId) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = Some(from);
        while let Some(at) = next.filter(|at| seen.insert(*at)) {
            if at == to {
                return true;
            }
            next = self.tasks.get(&at).and_then(successor).map(|(to, _)| to);
        }
        false
    }

    /// The tasks of the row's edges that are not met.
    pub(crate) fn unmet_deps(&self, row: &Task) -> BTreeSet<TaskId> {
        row.deps
            .iter()
            .filter(|(dep, until)| self.edge_state(**dep, **until) != EdgeState::Met)
            .map(|(dep, _)| *dep)
            .collect()
    }

    /// The checks of `core task remove-dep`: a `done` edge of a row that has
    /// not started. An `ended` edge is the core's own (F4-J23).
    pub(crate) fn can_remove_dep(&self, task_id: TaskId, dep: TaskId) -> Result<(), Refused> {
        let Some(task) = self.tasks.get(&task_id) else {
            return Err(Refused(format!("{task_id} is not a task")));
        };
        let why = match task.deps.get(&dep) {
            _ if !task.state.is_unstarted() => {
                format!("{task_id} has started or ended, so it does not wait for a dep")
            }
            Some(Until::Done) => return Ok(()),
            Some(Until::Ended) => format!(
                "the core set the dep of {task_id} on {dep}, which ends once {dep} has ended: \
                 no command removes it"
            ),
            None => format!("{task_id} has no dep on {dep}"),
        };
        Err(Refused(why))
    }

    /// `task_id`, and every task that it waits for, over any number of edges.
    ///
    /// The edges of a `running` row count too. It can return to `queued`, and
    /// no move would then look for the cycle.
    pub(crate) fn waits_for(&self, task_id: TaskId) -> BTreeSet<TaskId> {
        let mut found = BTreeSet::from([task_id]);
        let mut open = vec![task_id];
        while let Some(at) = open.pop() {
            let live = self.tasks.get(&at).filter(|task| !task.state.is_terminal());
            for dep in live.into_iter().flat_map(|task| task.deps.keys()) {
                if found.insert(*dep) {
                    open.push(*dep);
                }
            }
        }
        found
    }
}
