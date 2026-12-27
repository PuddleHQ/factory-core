//! What ties a goal to the decisions about it (flow 11 §6.3), and which milestones a decision
//! holds (flow 11 §8.1). Every path that plans for a goal asks here first.

use super::{Goal, GoalState, Milestone, MilestoneState};
use crate::decision::{Decision, DecisionState, DecisionSubject};
use crate::ids::{DecisionId, GoalId, ItemId, TaskId};
use crate::model::{DropReason, TaskState};
use crate::state::{State, Task};
use std::collections::{BTreeMap, BTreeSet};

/// How a task or a goal waits for a decision.
pub(crate) enum Behind<'s> {
    /// By needs, edges and holds.
    Itself,
    Milestone(NeverReached<'s>),
}

/// A milestone that never starts before the decision is settled, because the decision holds
/// one that comes before it.
pub(crate) struct NeverReached<'s> {
    pub milestone: &'s Milestone,
    held: &'s Milestone,
}

impl NeverReached<'_> {
    pub(crate) fn in_words(&self, id: &DecisionId) -> String {
        format!(
            "{} starts after {}, and that cannot be done before {id} has an answer",
            self.milestone.milestone_id, self.held.milestone_id
        )
    }
}

/// What a search over needs, edges and holds met.
#[derive(Debug, Default)]
pub(crate) struct Way {
    /// A task on it needs the decision, or a goal waits for it.
    pub meets_it: bool,
    /// The place of the last milestone that a task on it waits for.
    pub milestone: Option<usize>,
}

impl State {
    fn rows_of(&self, goal: GoalId) -> impl Iterator<Item = &Task> {
        let rows = self.tasks.values();
        rows.filter(move |row| row.goal == Some(goal))
    }

    /// The decisions about the goal: a row of it asked, or needs one. A row that ended counts
    /// as before (F11-J30). For one that closed as a duplicate, the decision that replaced it.
    pub fn decisions_about(&self, goal: GoalId) -> impl Iterator<Item = &Decision> {
        let is_of_it = |task_id| {
            let row = self.tasks.get(task_id);
            row.is_some_and(|row| row.goal == Some(goal))
        };
        let asked = self.decisions.values().filter(|decision| {
            let subject = decision.asked.subject.as_ref();
            subject.is_some_and(|DecisionSubject::Task { task_id }| is_of_it(task_id))
        });
        let asked = asked.map(|decision| &decision.asked.decision_id);
        let needed = self.rows_of(goal).flat_map(|row| &row.needs);
        let about = asked
            .chain(needed)
            .filter_map(|id| self.needed_decision(id));
        let about: BTreeMap<&DecisionId, &Decision> =
            about.map(|it| (&it.asked.decision_id, it)).collect();
        about.into_values()
    }

    /// The decisions about the goal that are not closed and have no ruling in force. While
    /// there is one, nothing is planned for the goal and nobody judges it done (F11-J31).
    pub fn goal_waits_for(&self, goal: GoalId) -> impl Iterator<Item = &Decision> {
        let about = self.decisions_about(goal);
        about.filter(|decision| !decision.is_closed() && decision.in_force().is_none())
    }

    /// What a row needs that is planned for the goal: every decision about it that can still
    /// change (F11-J31).
    #[must_use]
    pub fn needs_of_a_planned_row(&self, goal: GoalId) -> Vec<DecisionId> {
        let about = self.decisions_about(goal);
        let can_change = about.filter(|decision| !decision.is_closed());
        can_change.map(|it| it.asked.decision_id.clone()).collect()
    }

    /// The items of the goal that no row covers. One that ended still counts, unless it went
    /// with a replaced option (flow 11 §6.2).
    #[must_use]
    pub fn uncovered(&self, goal: GoalId) -> Vec<ItemId> {
        let went_with_an_option = |row: &&Task| {
            matches!(
                row.state,
                TaskState::Dropped {
                    reason: DropReason::RulingReplaced { .. }
                }
            )
        };
        let rows = self.rows_of(goal).filter(|row| !went_with_an_option(row));
        let covered: BTreeSet<&ItemId> = rows.flat_map(|row| &row.covers).collect();
        let items = self.goals.get(&goal).into_iter().flat_map(Goal::items);
        items.filter(|item| !covered.contains(item)).collect()
    }

    /// Why the task cannot go on before the decision is settled (flow 2 §2). `None` when it
    /// can.
    pub(crate) fn behind(&self, task_id: TaskId, id: &DecisionId) -> Option<Behind<'_>> {
        let way = self.way_to(id, [task_id]);
        if way.meets_it {
            return Some(Behind::Itself);
        }
        let never = self.never_reached(way.milestone?, id)?;
        Some(Behind::Milestone(never))
    }

    /// The milestone at `place`, when the decision holds one before it.
    pub(crate) fn never_reached(&self, place: usize, id: &DecisionId) -> Option<NeverReached<'_>> {
        let held = self.first_milestone_held_by(id).filter(|it| *it < place)?;
        Some(NeverReached {
            milestone: self.milestones.get(place)?,
            held: self.milestones.get(held)?,
        })
    }

    /// The place of the first milestone that cannot be `done` before the decision is settled
    /// (F11-J33). A goal of a later one can wait for the decision only because it holds an
    /// earlier one, so each milestone that is found can lead to one before it.
    fn first_milestone_held_by(&self, id: &DecisionId) -> Option<usize> {
        let keeps = |goal: &&Goal| matches!(goal.state, GoalState::Open | GoalState::Closing);
        let goals = self.goals.values().filter(keeps);
        let ways = goals.filter_map(|goal| {
            let (place, milestone) = self.milestone_with(goal.goal_id)?;
            let is_done = milestone.state == MilestoneState::Done;
            (!is_done).then(|| (place, self.way_of(goal.goal_id, id)))
        });
        let ways: Vec<(usize, Way)> = ways.collect();
        let mut first = None;
        loop {
            let is_held = |way: &Way| {
                let is_behind = |first| way.milestone.is_some_and(|last| first < last);
                way.meets_it || first.is_some_and(is_behind)
            };
            let held = ways.iter().filter(|(_, way)| is_held(way));
            let next = held.map(|(place, _)| *place).min();
            if next == first {
                return first;
            }
            first = next;
        }
    }

    /// The way from the goal to the decision: over its unfinished rows, and over the tasks that
    /// the decisions about it are held on.
    fn way_of(&self, goal: GoalId, id: &DecisionId) -> Way {
        let mut from: Vec<TaskId> = self.rows_of(goal).map(|row| row.task_id).collect();
        for decision in self.goal_waits_for(goal) {
            if decision.asked.decision_id == *id {
                return Way {
                    meets_it: true,
                    milestone: None,
                };
            }
            if let DecisionState::Held { until } = decision.state {
                from.push(until);
            }
        }
        self.way_to(id, from)
    }
}
