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
            fault_of: None,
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
    ///
    /// Whoever dropped the last one gave the work up. That is no word on what had merged by
    /// then, of that row or of one before it: it is in the product until the undo takes it.
    /// Then the copy is that of the row whose work merged, or of the last copy of the work.
    fn to_do_again(&self, row: &'s Task) -> Vec<TaskId> {
        let mut again = Vec::new();
        let mut seen = BTreeSet::new();
        let mut open = vec![(row.task_id, None, None)];
        while let Some((at, before, merged)) = open.pop() {
            // Two tasks can each have ended as a duplicate of the other.
            let Some(at) = self.state.tasks.get(&at).filter(|_| seen.insert(at)) else {
                continue;
            };
            let asked: Vec<&Task> = self.state.asked_before(at).collect();
            let wanted = self.last_wanted(at).filter(|it| it.fix_of.is_none());
            let wanted = wanted.or(before);
            // The work of a repair goes with the pull request that it repairs.
            let repaired = at.fix_of.as_ref();
            let repaired = repaired.and_then(|fix| self.state.tasks.get(&fix.task_id));
            let worker = repaired.unwrap_or(at);
            let is_undone = self.replaced.has(worker);
            let has_merged = is_undone && self.state.merge_that_stays(worker).is_some();
            let merged = if has_merged { wanted } else { merged };
            let lost = if undo::is_dropped(worker) {
                merged
            } else {
                wanted.filter(|_| is_undone)
            };
            if let Some(copy) = asked.iter().find_map(|it| self.state.any_copy(it)) {
                let has_it = |it: &Task| asked.iter().any(|row| row.task_id == it.task_id);
                let nearest = self.last_wanted(copy);
                let merged = merged.map(|it| nearest.filter(|_| has_it(it)).unwrap_or(it));
                open.push((copy.task_id, wanted, merged));
                continue;
            }
            match self.next(at) {
                Some(next) => open.extend(next.into_iter().map(|it| (it, wanted, merged))),
                None => again.extend(lost.map(|it| it.task_id)),
            }
        }
        again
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
        let goal = self.state.open_goal(row);
        let covers = goal.map_or_else(Vec::new, |_| row.covers.clone());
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
            goal,
            priority: row.priority,
            footprint: row.footprint.clone(),
            required_tags: row.required_tags.clone(),
            deps: deps.filter(|edge| edge.until == Until::Done).collect(),
            needs: once_each(needs.chain([id])),
            source: row.source.clone(),
            fix_of: None,
            rulings: row.rulings.clone(),
            covers,
            fault_of: row.fault_of,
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
