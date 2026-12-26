//! The edges between tasks (flow 4 §2): what one waits for, and what becomes
//! of it when the task behind it ends without doing the work.

use crate::decision::{CarriedBy, Decision, DecisionState};
use crate::ids::{DecisionId, TaskId};
use crate::model::{DepCause, DropReason, TaskSource, TaskState, Until};
use crate::state::{LandingRecord, Refused, State, Task};
use std::collections::{BTreeMap, BTreeSet};
use std::slice;

/// Where an edge stands. The waiting filter, the move and the alert all read
/// it from [`State::edge_state`], so an edge that moves or is lost is never
/// met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EdgeState {
    Met,
    Waiting,
    /// Other tasks do the work now: after a redesign each row of its option, and
    /// else one.
    Moves {
        to: Vec<TaskId>,
        cause: DepCause,
    },
    /// The task ended and nobody does its work. Only a person can end this
    /// wait.
    Lost,
}

/// The task that does the work of an ended one. After a redesign it is the first of
/// several, and [`State::successors`] has them all.
fn successor(task: &Task) -> Option<(&TaskId, DepCause)> {
    match &task.state {
        TaskState::Done { finished_by } => Some((finished_by.as_ref()?, DepCause::FinishedBy)),
        TaskState::Dropped {
            reason: DropReason::DuplicateOf { task_id },
        } => Some((task_id, DepCause::Duplicate)),
        TaskState::Dropped {
            reason: DropReason::User | DropReason::PrClosed | DropReason::Redesign,
        }
        | TaskState::Queued { .. }
        | TaskState::Running
        | TaskState::Paused { .. }
        | TaskState::Blocked { .. } => None,
    }
}

/// Whether a PR of a task that ended is open. The core opens no other one for it
/// (F6-J140), and links one that just opened before it reads any edge.
fn has_open_pr(state: &State, task: &Task) -> bool {
    let is_open = |pr| state.landing(pr).is_some_and(LandingRecord::is_open);
    task.prs.iter().any(is_open)
}

impl State {
    /// The state of an edge to `dep`. It does not look for a cycle: that takes
    /// a search, and only a move can close one.
    pub(crate) fn edge_state(&self, dep: TaskId, until: Until) -> EdgeState {
        let Some(task) = self.tasks.get(&dep) else {
            return EdgeState::Lost;
        };
        if let Some((to, cause)) = self.successors(task)
            && !self.goes_round(dep)
        {
            let to = to.to_vec();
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

    /// Every task that does the work of an ended one: all rows of the option that the
    /// redesign of that task carried out (flow 4 §2), or else one.
    pub(crate) fn successors<'s>(&'s self, task: &'s Task) -> Option<(&'s [TaskId], DepCause)> {
        let (first, cause) = successor(task)?;
        let of_the_option = || {
            let TaskSource::Decision { decision_id, .. } = &self.tasks.get(first)?.source else {
                return None;
            };
            let decision = self.decisions.get(decision_id)?;
            let is_of_it = decision.redesign_of() == Some(task.task_id);
            match &decision.ruling.as_ref()?.carried_by {
                Some(CarriedBy::Tasks { tasks }) if is_of_it => Some(&tasks[..]),
                _ => None,
            }
        };
        let to = of_the_option().unwrap_or_else(|| slice::from_ref(first));
        Some((to, cause))
    }

    fn successors_of(&self, task_id: TaskId) -> &[TaskId] {
        let to = self.tasks.get(&task_id).and_then(|it| self.successors(it));
        to.map_or(&[], |(to, _)| to)
    }

    /// `task_id`, and every task that its work went to, over any number of steps, in
    /// the order in which the walk meets them. One that leads back to an earlier one
    /// comes once.
    pub(crate) fn followed_by(&self, task_id: TaskId) -> Vec<TaskId> {
        let mut found = vec![task_id];
        let mut seen = BTreeSet::from([task_id]);
        let mut at = 0;
        while let Some(next) = found.get(at) {
            let next = self.successors_of(*next).iter().copied();
            found.extend(next.filter(|to| seen.insert(*to)));
            at += 1;
        }
        found
    }

    /// Whether the successors of `task_id` lead into a circle, as when two tasks were
    /// each dropped as a duplicate of the other. An edge would then move round for ever.
    fn goes_round(&self, task_id: TaskId) -> bool {
        self.meets_a_circle(task_id, &mut BTreeMap::new())
    }

    /// `walked` has each task that the walk came to, with whether it still looks at what
    /// comes after that task.
    fn meets_a_circle(&self, task_id: TaskId, walked: &mut BTreeMap<TaskId, bool>) -> bool {
        if let Some(is_open) = walked.get(&task_id) {
            return *is_open;
        }
        walked.insert(task_id, true);
        let mut next = self.successors_of(task_id).iter();
        let is_met = next.any(|to| self.meets_a_circle(*to, walked));
        walked.insert(task_id, false);
        is_met
    }

    /// The task that a hold on `task_id` ends at: `task_id` itself, or the last of
    /// its successors, by the first one after a redesign (flow 2 §2). When they go round,
    /// it is one of the circle, and [`State::edge_state`] says `Lost` for each of those.
    pub(crate) fn last_successor(&self, task_id: TaskId) -> TaskId {
        let mut seen = BTreeSet::new();
        let mut last = task_id;
        while seen.insert(last) {
            let Some((to, _)) = self.tasks.get(&last).and_then(successor) else {
                break;
            };
            last = *to;
        }
        last
    }

    /// What each `research` row found out that `row` waited for, in the order of
    /// their ids. An edge moves to the task that does the work in the end, so the
    /// row names the one that has the findings.
    pub fn findings_for<'a>(&'a self, row: &'a Task) -> impl Iterator<Item = (&'a Task, &'a str)> {
        let waited_for = row.deps.keys().filter_map(|dep| self.tasks.get(dep));
        waited_for.filter_map(|dep| Some((dep, dep.brief.findings.as_deref()?)))
    }

    /// Whether `to` is `from`, or one of its successors.
    pub(crate) fn is_followed_by(&self, from: TaskId, to: TaskId) -> bool {
        self.followed_by(from).contains(&to)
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

    /// Whether the task waits for the decision (flow 2 §2): it needs the decision, or
    /// it waits for a task that does, over any number of edges, needs and holds. A
    /// need on a decision that is in force is met, and no wait goes on behind it.
    pub(crate) fn waits_for_decision(&self, task_id: TaskId, id: &DecisionId) -> bool {
        let mut seen = BTreeSet::from([task_id]);
        let mut open = vec![task_id];
        while let Some(at) = open.pop() {
            let live = self.tasks.get(&at).filter(|task| !task.state.is_terminal());
            let Some(row) = live else {
                continue;
            };
            let needed = row
                .needs
                .iter()
                .filter_map(|need| self.needed_decision(need));
            let unmet: Vec<&Decision> = needed.filter(|it| it.in_force().is_none()).collect();
            if unmet.iter().any(|it| it.asked.decision_id == *id) {
                return true;
            }
            let held_on = unmet.iter().filter_map(|it| match it.state {
                DecisionState::Held { until } => Some(until),
                DecisionState::Raised
                | DecisionState::Open
                | DecisionState::Defaulted
                | DecisionState::Answered { .. } => None,
            });
            let next = row.deps.keys().copied().chain(held_on);
            open.extend(next.filter(|task| seen.insert(*task)));
        }
        false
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
