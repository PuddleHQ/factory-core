//! What the replacement of a ruling adds to the board (flow 2 §7.1): the undo of the old
//! option, and a copy of each task that ran with it and that no option makes again. It
//! comes in the batch that carries the new option out.

use super::attempts::once_each;
use super::{carry, undo};
use crate::decision::{Decision, OptionRow, Replaced, RowGoal, UndoPlan, quoted};
use crate::ids::{DecisionId, Tags, TaskId};
use crate::model::{Edge, Footprint, TaskKind, TaskSource, TaskState, Until};
use crate::payload::{CopiedTask, TaskCreated};
use crate::state::{State, Task};
use std::collections::BTreeSet;
use std::iter;

impl State {
    /// The row, and those before it that it went on with after a question, the newest first.
    pub(super) fn asked_before<'s>(&'s self, row: &'s Task) -> impl Iterator<Item = &'s Task> {
        iter::successors(Some(row), |it| {
            let TaskSource::NeedsDecision { parent } = it.source else {
                return None;
            };
            self.tasks.get(&parent).filter(|_| parent < it.task_id)
        })
    }
}

/// The ruling that the one in force replaced.
pub(super) struct Old<'s> {
    state: &'s State,
    decision: &'s Decision,
    replaced: &'s Replaced,
}

impl<'s> Old<'s> {
    pub(super) fn of(state: &'s State, decision: &'s Decision) -> Option<Self> {
        Some(Self {
            state,
            decision,
            replaced: decision.replaced.last()?,
        })
    }

    /// The rows that undo it. There are none when nothing ran with it. What they wait for
    /// is in [`crate::waits`].
    pub(super) fn undo(
        &self,
        carried: &TaskCreated,
        ids: &mut impl Iterator<Item = TaskId>,
    ) -> Vec<TaskCreated> {
        let mut rows = self.state.tasks.values();
        if !rows.any(|row| row.fix_of.is_none() && self.replaced.is_in(&row.ran_with)) {
            return Vec::new();
        }
        let template = TaskCreated {
            // The work of the option is in the product, whatever becomes of its goal.
            goal: None,
            needs: Vec::new(),
            source: TaskSource::Revert {
                decision_id: self.decision.asked.decision_id.clone(),
                ruling_no: self.replaced.ruling.ruling_no,
            },
            rulings: Vec::new(),
            ..carried.clone()
        };
        let mut undo = carry::list(self.state, &self.undo_entries(), &template, ids);
        let leave_nothing = undo::leave_nothing(self.state, self.replaced);
        for row in &mut undo {
            row.text.push_str(&leave_nothing);
        }
        undo
    }

    /// The rows of the undo plan. Of their deps those on each other stay. A plan with no
    /// rows gives one, with its lists.
    fn undo_entries(&self) -> Vec<OptionRow> {
        let draft = self.decision.drafts.get(&self.replaced.ruling.draft_no);
        let plan = draft.and_then(|draft| draft.entry.undo_plan.clone());
        let plan = plan.unwrap_or_default();
        if plan.rows.is_empty() {
            return vec![self.undo_in_one(plan)];
        }
        let keys: Vec<String> = plan.rows.iter().map(|row| row.key.clone()).collect();
        let mut rows = plan.rows;
        for row in &mut rows {
            row.deps.retain(|dep| keys.contains(dep));
        }
        rows
    }

    fn undo_in_one(&self, plan: UndoPlan) -> OptionRow {
        let id = &self.decision.asked.decision_id;
        let option = quoted(&self.replaced.ruling.option_id);
        let lists = [
            ("Files", &plan.files),
            ("Configuration", &plan.config),
            ("Knobs", &plan.knobs),
            ("Pull requests", &plan.prs),
        ];
        let lists = lists.iter().filter(|(_, list)| !list.is_empty());
        let lists = lists.map(|(what, list)| format!("{what}: {}", list.join(", ")));
        let what = format!(
            "Another option replaced {option} of {id}. Take back what was done for {option}."
        );
        let text: Vec<String> = iter::once(what).chain(lists).collect();
        OptionRow {
            key: "undo".to_owned(),
            kind: TaskKind::Worker,
            name: format!("undo {option} of {id}"),
            text: text.join("\n"),
            footprint: Footprint {
                files: plan.files,
                area: String::new(),
            },
            required_tags: Tags::new(),
            deps: Vec::new(),
            goal: RowGoal::Maintenance,
        }
    }

    /// One copy for all work that the undo takes back and that no option asked for.
    pub(super) fn copies(
        &self,
        ids: &mut impl Iterator<Item = TaskId>,
    ) -> Vec<(TaskCreated, CopiedTask)> {
        let rows = self.state.tasks.values();
        let again: BTreeSet<TaskId> = rows.flat_map(|row| self.to_do_again(row)).collect();
        let again = again.iter().filter_map(|row| self.state.tasks.get(row));
        again
            .zip(ids)
            .map(|(row, task_id)| self.copy(row, task_id))
            .collect()
    }

    /// The rows whose copies do the work of `row` once more. The work can have gone on in
    /// other rows, and only the last of them say whether it still stands. For each one that
    /// is undone it is the last row on the way there that no old option made.
    fn to_do_again(&self, row: &'s Task) -> Vec<TaskId> {
        let again = self.follow(row, None, &mut BTreeSet::new());
        again.unwrap_or_default()
    }

    /// `None` when a person dropped each row that the work of `at` went on in, and none of it
    /// had merged. A drop ends a row, and not its work: another row can have that, and what
    /// merged is in the product until the undo takes it. Then the copy is that of the row
    /// whose work merged, or of the last copy of it.
    fn follow(
        &self,
        at: &'s Task,
        before: Option<&'s Task>,
        way: &mut BTreeSet<TaskId>,
    ) -> Option<Vec<TaskId>> {
        // Two tasks can each have ended as a duplicate of the other.
        if !way.insert(at.task_id) {
            return Some(Vec::new());
        }
        let wanted = self.last_wanted(at).filter(|it| it.fix_of.is_none());
        let wanted = wanted.or(before);
        // The work of a repair goes with the pull request that it repairs.
        let repaired = at.fix_of.as_ref();
        let repaired = repaired.and_then(|fix| self.state.tasks.get(&fix.task_id));
        let worker = repaired.unwrap_or(at);
        let is_undone = self.replaced.has(worker);
        let copy = self.copy_of_work(at).map(|copy| vec![copy.task_id]);
        let found = if let Some(next) = copy.or_else(|| self.next(at)) {
            let next = next.iter().filter_map(|it| self.state.tasks.get(it));
            let ends: Vec<_> = next.map(|it| self.follow(it, wanted, way)).collect();
            let has_one = ends.is_empty() || ends.iter().any(Option::is_some);
            has_one.then(|| ends.into_iter().flatten().flatten().collect())
        } else if undo::is_dropped(worker) {
            None
        } else {
            let row = wanted.filter(|_| is_undone);
            Some(row.map(|it| it.task_id).into_iter().collect())
        };
        way.remove(&at.task_id);
        if found.is_some() {
            return found;
        }
        let has_merged = |it: &Task| self.state.merge_that_stays(it).is_some();
        // What a row merged before it left the rest to others is only a part.
        if undo::is_dropped(worker) && !is_undone && has_merged(worker) {
            return Some(Vec::new());
        }
        let mut rows = iter::once(worker).chain(self.state.asked_before(at));
        let taken = rows.find(|it| self.replaced.has(it) && has_merged(it))?;
        let own = self.last_wanted(taken).filter(|_| at.fix_of.is_none());
        let row = own.or(before).map(|it| self.newest(it).task_id);
        Some(row.into_iter().collect())
    }

    /// The copy of the row, or of one before it that asked a question.
    fn copy_of_work(&self, row: &'s Task) -> Option<&'s Task> {
        let mut asked = self.state.asked_before(row);
        asked.find_map(|it| self.state.copy(it))
    }

    /// The last copy of the work of `row` that no old option made, or `row`.
    fn newest(&self, row: &'s Task) -> &'s Task {
        let copy = |it: &&'s Task| {
            let copy = self.copy_of_work(it);
            copy.filter(|copy| !self.is_made_for_an_old_one(copy))
        };
        iter::successors(Some(row), copy).last().unwrap_or(row)
    }

    /// Where the work of a row without a copy went: to the rows of the option after a
    /// redesign, or to the one that it names.
    fn next(&self, row: &'s Task) -> Option<Vec<TaskId>> {
        // The rows of this option have the work, and they are not there yet.
        if self.decision.redesign_of() == Some(row.task_id) {
            return Some(Vec::new());
        }
        Some(self.state.named(row)?.0)
    }

    /// The row, or the last one before it that asked a question and that no old option made.
    fn last_wanted(&self, row: &'s Task) -> Option<&'s Task> {
        let mut asked = self.state.asked_before(row);
        asked.find(|it| !self.is_made_for_an_old_one(it))
    }

    fn is_made_for_an_old_one(&self, row: &Task) -> bool {
        let is_old = |named| self.state.replaced_ruling(named).is_some();
        self.replaced.is_in(&row.rulings) || row.rulings.iter().any(is_old)
    }

    /// The copy needs the decision, also when its original did not and left its work to a row
    /// of the option. So it waits for the undo, and follows the option after this one. A
    /// question about how the original goes on is not about the copy, which starts afresh.
    fn copy(&self, row: &Task, task_id: TaskId) -> (TaskCreated, CopiedTask) {
        let id = &self.decision.asked.decision_id;
        let is_about_it = |need: &&DecisionId| {
            let decision = self.state.decisions.get(*need);
            decision.and_then(Decision::redesign_of) == Some(row.task_id)
        };
        let needs = row.needs.iter().filter(|need| !is_about_it(need));
        let deps = row.deps.iter().map(|(dep, until)| Edge {
            task_id: *dep,
            until: *until,
        });
        let created = TaskCreated {
            task_id,
            repo: row.repo.clone(),
            title: row.title.clone(),
            text: row.text.clone(),
            kind: row.kind,
            goal: self.state.open_goal(row),
            priority: row.priority,
            footprint: row.footprint.clone(),
            required_tags: row.required_tags.clone(),
            deps: deps.filter(|edge| edge.until == Until::Done).collect(),
            needs: once_each(needs.chain([id])),
            source: row.source.clone(),
            fix_of: None,
            rulings: row.rulings.clone(),
        };
        let copied = CopiedTask {
            task_id,
            copy_of: row.task_id,
            state: if matches!(row.state, TaskState::Paused { .. }) {
                row.state.clone()
            } else {
                TaskState::QUEUED
            },
        };
        (created, copied)
    }
}
