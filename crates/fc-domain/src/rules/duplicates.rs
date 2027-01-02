//! The rows that ended as a duplicate of a task that is dropped. They have ended, so nothing
//! else shows that nobody does their work (F4-J107).

use super::ADD_A_TASK;
use super::investigator::in_quotes;
use super::undo;
use crate::decision::listed;
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Alert, AlertKind, DropReason, Subject, TaskSource, TaskState};
use crate::state::{State, Task};
use std::collections::BTreeSet;
use std::iter;

/// The alert on the drop of `gone`, in the batch that ends it. That on an option which nobody
/// undoes any more names these rows itself.
pub(super) fn told_of_the_drop(state: &State, gone: &Task) -> Option<EventBody> {
    if state.undoes(gone.task_id).is_some() {
        return None;
    }
    let end = End { gone, of: None };
    end.told(
        state,
        &format!(
            "{} was dropped, and no task does the work of these any more, which ended as \
             duplicates",
            gone.task_id
        ),
    )
}

/// The alert on the end of `row` as a duplicate of `original`, when nobody does the work of that
/// one. Others can have ended as a duplicate of `row` before.
pub(super) fn told_of_the_end(state: &State, row: &Task, original: TaskId) -> Option<EventBody> {
    let end = End {
        gone: row,
        of: Some(original),
    };
    end.told(
        state,
        &format!(
            "{} ended as a duplicate of {original}, whose work was dropped, and no task does the \
             work of these any more",
            row.task_id
        ),
    )
}

/// The rows whose work was lost with the drop of `gone`.
pub(super) fn lost_with(state: &State, gone: &Task) -> Option<String> {
    let rows = End { gone, of: None }.lost(state);
    (!rows.is_empty()).then(|| in_words(state, &rows))
}

/// Whether the work that went to `gone` merged after all. GitHub can merge a pull request before
/// it hears of the close.
pub(super) fn has_merged(state: &State, gone: TaskId) -> bool {
    state.tasks.get(&gone).is_some_and(|gone| {
        let end = End { gone, of: None };
        let mut had_it = end.had_the_work_of(state, gone).into_iter();
        had_it.any(|task| end.is_dropped(task) && state.merge_that_stays(task).is_some())
    })
}

/// The end of a row as dropped, which the state does not have yet.
struct End<'s> {
    gone: &'s Task,
    /// The task that it is a duplicate of.
    of: Option<TaskId>,
}

impl<'s> End<'s> {
    fn told(&self, state: &'s State, what: &str) -> Option<EventBody> {
        let rows = self.lost(state);
        let goes_with_a_goal = rows.iter().any(|row| state.open_goal(row).is_some());
        let lane = if goes_with_a_goal {
            ". For one of a goal, `--goal <goal>` takes the place of `--maintenance`"
        } else {
            ""
        };
        (!rows.is_empty()).then(|| {
            let rows = in_words(state, &rows);
            EventBody::AlertRaised(Alert {
                kind: AlertKind::DuplicatesDropped,
                subject: Subject::Task {
                    task_id: self.gone.task_id,
                },
                detail: format!(
                    "{what}: {rows}. If it still matters, add it again: {ADD_A_TASK}{lane}"
                ),
            })
        })
    }

    /// When the work of `gone` went elsewhere before, its end takes nothing from anybody.
    fn lost(&self, state: &'s State) -> Vec<&'s Task> {
        if state.successors(self.gone).is_some() {
            return Vec::new();
        }
        let rows = state.tasks.values();
        rows.filter(|row| self.is_lost(state, row)).collect()
    }

    /// Whether `row` ended as a duplicate, and with this end nobody does its work. Nobody misses
    /// that when nobody asks for the row any more, nor for one that asked a question before it.
    /// Whoever drops a row that goes on with this one knows what it was for.
    fn is_lost(&self, state: &'s State, row: &'s Task) -> bool {
        let mut asked = state.asked_before(row);
        let wanted = asked.find(|it| state.nobody_asks_for(it).is_none());
        let is_told = wanted.is_some_and(|it| !self.goes_on_with(state, it));
        if self.duplicate_of(row).is_none() || !is_told {
            return false;
        }
        let had_it = self.had_the_work_of(state, row);
        let is_gone = |task: &&Task| {
            if self.is_dropped(task) {
                state.merge_that_stays(task).is_none()
            } else {
                // The owner of a repair is in `had_it` too, and decides once the repair ended.
                let is_ended_repair = task.fix_of.is_some() && task.state.is_terminal();
                is_ended_repair || state.successors(task).is_some()
            }
        };
        had_it.iter().any(|task| task.task_id == self.gone.task_id) && had_it.iter().all(is_gone)
    }

    /// Whether `gone` is a copy of `row`, or went on from one after a question.
    fn goes_on_with(&self, state: &State, row: &Task) -> bool {
        let before = |it: &&Task| {
            let asked = if let TaskSource::NeedsDecision { parent } = it.source {
                Some(parent)
            } else {
                None
            };
            let before = state.tasks.get(&it.copy_of.or(asked)?);
            before.filter(|before| before.task_id < it.task_id)
        };
        iter::successors(before(&self.gone), before).any(|it| it.task_id == row.task_id)
    }

    fn duplicate_of(&self, row: &Task) -> Option<TaskId> {
        if row.task_id == self.gone.task_id {
            return self.of;
        }
        let TaskState::Dropped {
            reason: DropReason::DuplicateOf { task_id },
        } = row.state
        else {
            return None;
        };
        Some(task_id)
    }

    fn is_dropped(&self, task: &Task) -> bool {
        task.task_id == self.gone.task_id || undo::is_dropped(task)
    }

    /// `row`, and every task that its work went to, over any number of steps. The work of a repair
    /// is that of the row whose pull request it repairs: that one goes on without the repair. The
    /// work of a copy is that of its original, which can have merged it. One that worked for an old
    /// option did other work.
    fn had_the_work_of(&self, state: &'s State, row: &'s Task) -> Vec<&'s Task> {
        let mut had_it = vec![row];
        let mut seen = BTreeSet::from([row.task_id]);
        let mut at = 0;
        while let Some(task) = had_it.get(at).copied() {
            // The copy of a duplicate has its work, and not the task that it names. What a person
            // gave up goes to a copy only, and not to the option that applies now.
            let reason = DropReason::User;
            let to = if task.state == (TaskState::Dropped { reason }) {
                state.copy(task).map(|copy| vec![copy.task_id])
            } else {
                state.successors(task).map(|(to, _)| to)
            };
            let to = to.unwrap_or_else(|| self.duplicate_of(task).into_iter().collect());
            let owner = task.fix_of.as_ref().map(|fix| fix.task_id);
            let original = task.copy_of.and_then(|of| state.tasks.get(&of));
            let original = original.filter(|it| !state.is_of_a_replaced_ruling(it));
            let to = to.into_iter().chain(owner);
            let to = to.chain(original.map(|it| it.task_id));
            let new = to.filter(|to| seen.insert(*to));
            had_it.extend(new.filter_map(|to| state.tasks.get(&to)));
            at += 1;
        }
        had_it
    }
}

fn in_words(state: &State, rows: &[&Task]) -> String {
    listed(rows.iter().map(|row| named(state, row)))
}

/// No command prints the text of a dropped row, so the alert has its title.
fn named(state: &State, row: &Task) -> String {
    let of_goal = state.open_goal(row).map(|goal| format!(" of {goal}"));
    let (id, title) = (row.task_id, in_quotes(&row.title));
    format!("{id} ({title}{})", of_goal.unwrap_or_default())
}
