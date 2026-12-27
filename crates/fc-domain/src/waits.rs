//! Who waits for whom (flow 2 §7.2). [`State::waits_on`] is the one answer to what a row
//! waits for, and it reads the board on every pass.
//!
//! 1. A row waits for its deps.
//! 2. A row that needs a decision waits for each task that undoes a replaced option of it.
//!    A repair does not, and neither does a row with the same undo.
//! 3. A task that undoes an option waits for each row of that option that is at work.
//! 4. Where these waits go round, the newest undo in the ring does not wait for the next
//!    task in it. A wait that an older undo lost in this way closes no ring.
//!
//! So no ring is left, however long it is. Deps alone make none (`rules/edges.rs`), and
//! a row of a replaced option that is at work runs or has ended, so each ring has an undo,
//! and rule 4 opens it at the newest one. That one goes first because it can bring back
//! what an older one took away, and never the other way round.

use crate::decision::Replaced;
use crate::edges::EdgeState;
use crate::ids::TaskId;
use crate::model::{RulingRef, TaskSource};
use crate::state::{LandingRecord, State, Task};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::iter;

type Waits = BTreeMap<TaskId, BTreeSet<TaskId>>;

impl Replaced {
    /// Tasks are numbered in the order in which they come, so the higher one is the newer
    /// undo.
    fn made(&self) -> Option<&TaskId> {
        self.undone_by.first()
    }

    /// Whether the row was made for the option or ran with it. A repair follows its pull
    /// request, whatever it ran with.
    pub(crate) fn has(&self, row: &Task) -> bool {
        row.fix_of.is_none() && (self.is_in(&row.rulings) || self.is_in(&row.ran_with))
    }

    pub(crate) fn is_in(&self, named: &[RulingRef]) -> bool {
        named.iter().any(|named| {
            named.decision_id == self.decision_id && named.ruling_no == self.ruling.ruling_no
        })
    }
}

impl State {
    /// The tasks that the row waits for.
    pub(crate) fn waits_on(&self, row: &Task) -> BTreeSet<TaskId> {
        self.without_rings(row, &mut BTreeMap::new())
    }

    /// `known` has the answer for each task with an undo that the search met before.
    fn without_rings(&self, row: &Task, known: &mut Waits) -> BTreeSet<TaskId> {
        let mut found = self.must_follow(row);
        let Some(own) = self.undoes(row.task_id) else {
            return found;
        };
        if let Some(known) = known.get(&row.task_id) {
            return known.clone();
        }
        found.retain(|it| own.undone_by.contains(it) || !self.comes_back(*it, row, own, known));
        known.insert(row.task_id, found.clone());
        found
    }

    /// The tasks that a run of the row goes before by rule 4, although the rules 1 to 3 have
    /// them first.
    #[must_use]
    pub fn goes_before(&self, row: &Task) -> Vec<TaskId> {
        let first = self.must_follow(row);
        first.difference(&self.waits_on(row)).copied().collect()
    }

    /// What the rules 1 to 3 say.
    pub(crate) fn must_follow(&self, row: &Task) -> BTreeSet<TaskId> {
        let edges = row.deps.iter();
        let unmet = edges.filter(|(dep, until)| self.edge_state(**dep, **until) != EdgeState::Met);
        let mut found: BTreeSet<TaskId> = unmet.map(|(dep, _)| *dep).collect();
        if !self.has_undos || row.fix_of.is_some() {
            return found;
        }
        let own = self.undoes(row.task_id);
        let needed = row.needs.iter().filter_map(|id| self.needed_decision(id));
        let old = needed.flat_map(|decision| &decision.replaced);
        let old = old.filter(|old| own.is_none_or(|own| own.made() != old.made()));
        let undo = old.flat_map(|old| &old.undone_by);
        let undo = undo.filter_map(|id| self.tasks.get(id));
        found.extend(
            undo.filter(|it| !it.state.is_terminal())
                .map(|it| it.task_id),
        );
        if let Some(own) = own {
            let of_it = self.tasks.values().filter(|it| own.has(it));
            found.extend(of_it.filter(|it| self.is_at_work(it)).map(|it| it.task_id));
        }
        found
    }

    /// Whether `from` waits for the row in its turn, over any number of tasks and no newer
    /// undo than the one that the row has.
    fn comes_back(&self, from: TaskId, row: &Task, own: &Replaced, known: &mut Waits) -> bool {
        let behind = self.all_from(from, |it| {
            // A row that runs waits for nothing. If it has to start again, the ring is there.
            if !it.state.is_unstarted() {
                return BTreeSet::new();
            }
            match self
                .undoes(it.task_id)
                .map(|undo| undo.made().cmp(&own.made()))
            {
                Some(Ordering::Greater) => BTreeSet::new(),
                Some(Ordering::Less) => self.without_rings(it, known),
                Some(Ordering::Equal) | None => self.must_follow(it),
            }
        });
        behind.contains(&row.task_id)
    }

    /// The option that the task undoes: the core made the task for that, or the task went on
    /// with the work of one that undid it. There is never a second one.
    pub(crate) fn undoes(&self, task_id: TaskId) -> Option<&Replaced> {
        if !self.has_undos {
            return None;
        }
        let before = |it: &&Task| {
            let from = self.goes_on_from(&it.source)?;
            self.tasks.get(&from).filter(|_| from < it.task_id)
        };
        let mut way = iter::successors(self.tasks.get(&task_id), before);
        let decision_id = way.find_map(|it| {
            let TaskSource::Revert { decision_id, .. } = &it.source else {
                return None;
            };
            Some(decision_id)
        })?;
        let mut old = self.decisions.get(decision_id)?.replaced.iter();
        old.find(|old| old.undone_by.contains(&task_id))
    }

    /// The task whose work one with this source goes on with: after a question, with what a
    /// run left to a follow-up, or for a redesign. A copy has the source of its original.
    pub(crate) fn goes_on_from(&self, source: &TaskSource) -> Option<TaskId> {
        match source {
            TaskSource::NeedsDecision { parent } | TaskSource::FollowUp { parent } => Some(*parent),
            TaskSource::Decision { decision_id, .. } => {
                self.decisions.get(decision_id)?.redesign_of()
            }
            TaskSource::Cli
            | TaskSource::Fix
            | TaskSource::Steer { .. }
            | TaskSource::Revert { .. }
            | TaskSource::Surgery { .. } => None,
        }
    }

    /// Whether work of the row can still come to the integration branch: it has not ended, or
    /// a pull request of it is open, also one that it lost by a close and that somebody opened
    /// again. One that no poll can read does not count, because no poll would show its end.
    fn is_at_work(&self, row: &Task) -> bool {
        let is_seen = |it: &LandingRecord| it.is_open() && it.unreadable.is_none();
        !row.state.is_terminal() || self.prs_of(row).any(is_seen)
    }
}
