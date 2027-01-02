//! The edges between tasks (flow 4 §2): what one waits for, and what becomes
//! of it when the task behind it ends without doing the work.

use crate::decision::{Decision, DecisionState, Ruling};
use crate::goal::Way;
use crate::ids::{DecisionId, TaskId};
use crate::model::{DepCause, DropReason, TaskSource, TaskState, Until};
use crate::state::{LandingRecord, Refused, State, Task};
use std::collections::{BTreeMap, BTreeSet};
use std::{iter, slice};

/// Where an edge stands. The waiting filter, the move and the alert all read
/// it from [`State::edge_state`], so an edge that moves or is lost is never
/// met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EdgeState {
    Met,
    Waiting,
    /// Other tasks do the work now: each row of the option after a redesign or for a
    /// row of a replaced ruling, and else one.
    Moves {
        to: Vec<TaskId>,
        cause: DepCause,
    },
    /// Nobody does the work of the task: it ended, or belongs to a replaced ruling and
    /// has no successor. Only a person can end this wait.
    Lost,
}

/// The task that an ended one names for its work. After a redesign it is the first of
/// several, and [`State::successors`] has them all.
fn successor(task: &Task) -> Option<(&TaskId, DepCause)> {
    match &task.state {
        TaskState::Done { finished_by } => Some((finished_by.as_ref()?, DepCause::FinishedBy)),
        TaskState::Dropped {
            reason: DropReason::DuplicateOf { task_id },
        } => Some((task_id, DepCause::Duplicate)),
        TaskState::Dropped {
            reason:
                DropReason::User
                | DropReason::PrClosed
                | DropReason::Redesign
                | DropReason::RulingReplaced { .. }
                | DropReason::GoalWithdrawn { .. },
        }
        | TaskState::Queued { .. }
        | TaskState::Running
        | TaskState::Paused { .. }
        | TaskState::Blocked { .. } => None,
    }
}

/// The task that a row ended as a duplicate of.
fn duplicated(row: &Task) -> Option<&TaskId> {
    let named = successor(row).filter(|(_, cause)| *cause == DepCause::Duplicate);
    named.map(|(to, _)| to)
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
        // An `ended` edge waits for the end of the row, and not for its work.
        let moves = |cause| until == Until::Done || cause != DepCause::RulingReplaced;
        if let Some((to, cause)) = self.successors(task)
            && moves(cause)
            && !self.goes_round(dep)
        {
            return EdgeState::Moves { to, cause };
        }
        match (&task.state, until) {
            // The undo of the ruling takes the work back, also of one that is `done`.
            (_, Until::Done) if self.is_of_a_replaced_ruling(task) => EdgeState::Lost,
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

    /// Every task that does the work of another one: its copy, or the one that it names, or
    /// all rows of the option that its redesign carried out (flow 4 §2). For a row of a
    /// replaced ruling that names none, whatever its state, [`State::heirs`].
    pub(crate) fn successors(&self, task: &Task) -> Option<(Vec<TaskId>, DepCause)> {
        if let Some(copy) = self.copy(task) {
            return Some((vec![copy.task_id], DepCause::RulingReplaced));
        }
        self.named(task).or_else(|| {
            let rows = self.heirs(task);
            (!rows.is_empty()).then_some((rows, DepCause::RulingReplaced))
        })
    }

    /// The task that the row names for its work, or all rows of the option that its redesign
    /// carried out.
    pub(crate) fn named(&self, task: &Task) -> Option<(Vec<TaskId>, DepCause)> {
        let (first, cause) = successor(task)?;
        let of_the_option = || {
            let TaskSource::Decision { decision_id, .. } = &self.tasks.get(first)?.source else {
                return None;
            };
            let decision = self.decisions.get(decision_id)?;
            let is_of_it = decision.redesign_of() == Some(task.task_id);
            let ruling = decision.ruling.as_ref().filter(|_| is_of_it);
            ruling.map(Ruling::tasks).filter(|rows| !rows.is_empty())
        };
        let to = of_the_option().unwrap_or_else(|| slice::from_ref(first));
        Some((to.to_vec(), cause))
    }

    /// The copy of a row, which another option took along when it replaced one.
    pub(crate) fn copy(&self, row: &Task) -> Option<&Task> {
        // Every edge asks this, and most tasks can have none.
        if duplicated(row).is_none() && !self.is_of_a_replaced_ruling(row) {
            return None;
        }
        self.any_copy(row)
    }

    /// The same for a row that a person dropped too. Its edges stay, and the alert on them.
    pub(crate) fn any_copy(&self, row: &Task) -> Option<&Task> {
        let mut later = self.tasks.range(row.task_id..).map(|(_, it)| it);
        later.find(|it| it.copy_of == Some(row.task_id))
    }

    /// The tasks that the work of the row went to: those that it names, the copy of each of
    /// them or those that it names, and so on. The copy of the row itself is not one of them.
    fn went_to(&self, row: &Task) -> BTreeSet<TaskId> {
        let named = |it: &Task| self.named(it).map_or_else(Vec::new, |(to, _)| to);
        let mut found = BTreeSet::new();
        let mut open = named(row);
        while let Some(at) = open.pop() {
            if let Some(it) = self.tasks.get(&at).filter(|_| found.insert(at)) {
                let copy = self.copy(it).map(|copy| vec![copy.task_id]);
                open.extend(copy.unwrap_or_else(|| named(it)));
            }
        }
        found
    }

    /// Who has the work of a row of a replaced ruling (flow 2 §7.2), in the order of their
    /// ids: the copy of the nearest row that it was split off from, or else every row that
    /// carries out the decision of such a ruling now. Beside these the copy of each row
    /// whose work went to this one, since a task that waited for that work waits here now.
    fn heirs(&self, row: &Task) -> Vec<TaskId> {
        if !self.is_of_a_replaced_ruling(row) {
            return Vec::new();
        }
        let split_off_from = |it: &&Task| {
            let (TaskSource::FollowUp { parent } | TaskSource::NeedsDecision { parent }) =
                it.source
            else {
                return None;
            };
            // Each step goes to an older row, so the walk ends.
            self.tasks.get(&parent).filter(|_| parent < it.task_id)
        };
        let mut from = iter::successors(split_off_from(&row), split_off_from);
        let copy = from.find_map(|it| self.copy(it));
        let mut rows: BTreeSet<TaskId> = copy.iter().map(|copy| copy.task_id).collect();
        for old in self.replaced_rulings(row).filter(|_| copy.is_none()) {
            let decision = self.decisions.get(&old.decision_id);
            let next = decision.and_then(|decision| decision.ruling.as_ref());
            rows.extend(next.map_or(&[][..], Ruling::tasks));
        }
        for copy in self.tasks.values() {
            let of = copy.copy_of.and_then(|of| self.tasks.get(&of));
            if of.is_some_and(|of| self.went_to(of).contains(&row.task_id)) {
                rows.insert(copy.task_id);
            }
        }
        rows.into_iter().collect()
    }

    fn successors_of(&self, task_id: TaskId) -> Vec<TaskId> {
        let to = self.tasks.get(&task_id).and_then(|it| self.successors(it));
        to.map_or_else(Vec::new, |(to, _)| to)
    }

    /// `task_id`, and every task that its work went to, over any number of steps, in
    /// the order in which the walk meets them. One that leads back to an earlier one
    /// comes once.
    pub(crate) fn followed_by(&self, task_id: TaskId) -> Vec<TaskId> {
        let mut found = vec![task_id];
        let mut seen = BTreeSet::from([task_id]);
        let mut at = 0;
        while let Some(next) = found.get(at) {
            let next = self.successors_of(*next).into_iter();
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
        let mut next = self.successors_of(task_id).into_iter();
        let is_met = next.any(|to| self.meets_a_circle(to, walked));
        walked.insert(task_id, false);
        is_met
    }

    /// The task that a hold on `task_id` ends at: `task_id` itself, or the last of
    /// its successors, by the first one after a redesign (flow 2 §2). When they go round,
    /// it is one of the circle, and [`State::edge_state`] says `Lost` for each of those.
    ///
    /// `None` when they lead to a row of a replaced ruling that has no successor or more
    /// than one: no single task has the work then.
    pub(crate) fn last_successor(&self, task_id: TaskId) -> Option<TaskId> {
        let mut seen = BTreeSet::new();
        let mut last = task_id;
        while seen.insert(last)
            && let Some(task) = self.tasks.get(&last)
        {
            last = match (self.copy(task), successor(task)) {
                (Some(copy), _) => copy.task_id,
                (None, Some((to, _))) => *to,
                (None, None) if !self.is_of_a_replaced_ruling(task) => break,
                (None, None) => match self.heirs(task)[..] {
                    [only] => only,
                    _ => return None,
                },
            };
        }
        Some(last)
    }

    /// What each `research` row found out that `row` waited for, in the order of
    /// their ids. An edge moves to the task that does the work in the end, so the
    /// row names the one that has the findings.
    pub fn findings_for<'a>(&'a self, row: &'a Task) -> impl Iterator<Item = (&'a Task, &'a str)> {
        let waited_for = row.deps.keys().filter_map(|dep| self.tasks.get(dep));
        waited_for.filter_map(|dep| Some((dep, dep.brief.findings.as_deref()?)))
    }

    /// The checks of `core task remove-dep`: a `done` edge of a row that has
    /// not started. An `ended` edge is the core's own (F4-J23), and so is a wait for the undo
    /// of an option, or of an undo.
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
            None => match self.tasks.get(&dep) {
                Some(on) if self.waits_on(task).contains(&dep) => format!(
                    "{task_id} waits for {dep}, and no command removes that. {}",
                    self.how_it_ends(on)
                ),
                _ => format!("{task_id} has no dep on {dep}"),
            },
        };
        Err(Refused(why))
    }

    /// The way from these tasks to the decision (flow 2 §2): one of them needs it, or
    /// waits for a task that does, over any number of edges, needs and holds. A
    /// need on a decision that is in force is met, and no wait goes on behind it.
    ///
    /// The way also has the milestones that its rows wait for. [`State::behind`] says whether
    /// the decision holds one before these.
    pub(crate) fn way_to(&self, id: &DecisionId, from: impl IntoIterator<Item = TaskId>) -> Way {
        let mut way = Way::default();
        let mut open: Vec<TaskId> = from.into_iter().collect();
        let mut seen: BTreeSet<TaskId> = open.iter().copied().collect();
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
                way.meets_it = true;
                return way;
            }
            let awaited = self.awaited_milestone(row);
            let awaited = awaited.filter(|_| row.state.is_unstarted());
            way.milestone = way.milestone.max(awaited.map(|(place, _)| place));
            let held_on = unmet.iter().filter_map(|it| match it.state {
                DecisionState::Held { until } => Some(until),
                DecisionState::Raised
                | DecisionState::Open
                | DecisionState::Defaulted
                | DecisionState::Answered { .. } => None,
            });
            let next = self.waits_on(row).into_iter().chain(held_on);
            open.extend(next.filter(|task| seen.insert(*task)));
        }
        way
    }

    /// `task_id`, and every task that it waits for, over any number of edges.
    ///
    /// The edges of a `running` row count too. It can return to `queued`, and
    /// no move would then look for the cycle.
    pub(crate) fn waits_for(&self, task_id: TaskId) -> BTreeSet<TaskId> {
        self.all_from(task_id, |row| row.deps.keys().copied().collect())
    }

    /// `task_id`, and every task that `next` leads to, over any number of rows that have not
    /// ended.
    pub(crate) fn all_from(
        &self,
        task_id: TaskId,
        mut next: impl FnMut(&Task) -> BTreeSet<TaskId>,
    ) -> BTreeSet<TaskId> {
        let mut found = BTreeSet::from([task_id]);
        let mut open = vec![task_id];
        while let Some(at) = open.pop() {
            let live = self.tasks.get(&at).filter(|task| !task.state.is_terminal());
            open.extend(
                live.map(&mut next)
                    .into_iter()
                    .flatten()
                    .filter(|it| found.insert(*it)),
            );
        }
        found
    }
}
