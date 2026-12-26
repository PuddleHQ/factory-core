//! The rows that ended as a duplicate of a task that is dropped. They have ended, so nothing
//! else shows that nobody does their work (F4-J107).

use super::investigator::in_quotes;
use super::redesign;
use crate::decision::listed;
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Alert, AlertKind, DropReason, LandingState, Subject, TaskState};
use crate::state::{State, Task};
use std::collections::BTreeSet;

/// The whole command, because a person copies it out of the alert.
const WAY_OUT: &str = "If it still matters, add it again: `core task add --repo <repo> --title \
                       <title> --maintenance --priority <priority> --footprint-area <area> \
                       --text-file <file>`";

/// The alert on the drop of `gone`, in the batch that ends it.
pub(super) fn told_of_the_drop(state: &State, gone: &Task) -> Option<EventBody> {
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

/// Whether the work that went to `gone` merged after all. GitHub can merge a pull request before
/// it hears of the close.
pub(super) fn has_merged(state: &State, gone: TaskId) -> bool {
    state.tasks.get(&gone).is_some_and(|gone| {
        let end = End { gone, of: None };
        let mut had_it = end.had_the_work_of(state, gone).into_iter();
        had_it.any(|task| end.is_dropped(task) && merged(state, task))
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
        let rows = state.tasks.values().filter(|row| self.is_lost(state, row));
        let rows: Vec<&Task> = rows.collect();
        let goes_with_a_goal = rows.iter().any(|row| state.open_goal(row).is_some());
        let lane = if goes_with_a_goal {
            ". For one of a goal, `--goal <goal>` takes the place of `--maintenance`"
        } else {
            ""
        };
        (!rows.is_empty()).then(|| {
            let rows = listed(rows.iter().map(|row| named(state, row)));
            EventBody::AlertRaised(Alert {
                kind: AlertKind::DuplicatesDropped,
                subject: Subject::Task {
                    task_id: self.gone.task_id,
                },
                detail: format!("{what}: {rows}. {WAY_OUT}{lane}"),
            })
        })
    }

    /// Whether `row` ended as a duplicate, and with this end nobody does its work. Nobody misses
    /// that of a row that is unwanted itself.
    fn is_lost(&self, state: &'s State, row: &'s Task) -> bool {
        if self.duplicate_of(row).is_none() || state.unwanted(row).is_some() {
            return false;
        }
        let had_it = self.had_the_work_of(state, row);
        let is_gone = |task: &&Task| {
            if self.is_dropped(task) {
                !merged(state, task)
            } else {
                // The owner of a repair is in `had_it` too, and decides once the repair ended.
                let is_ended_repair = task.fix_of.is_some() && task.state.is_terminal();
                is_ended_repair || state.successors(task).is_some()
            }
        };
        had_it.iter().any(|task| task.task_id == self.gone.task_id) && had_it.iter().all(is_gone)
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
        task.task_id == self.gone.task_id || matches!(task.state, TaskState::Dropped { .. })
    }

    /// `row`, and every task that its work went to, over any number of steps. The work of a repair
    /// is that of the row whose pull request it repairs: that one goes on without the repair.
    fn had_the_work_of(&self, state: &'s State, row: &'s Task) -> Vec<&'s Task> {
        let mut had_it = vec![row];
        let mut seen = BTreeSet::from([row.task_id]);
        let mut at = 0;
        while let Some(task) = had_it.get(at).copied() {
            let to = state.successors(task).map_or_else(Vec::new, |(to, _)| to);
            let owner = task.fix_of.as_ref().map(|fix| fix.task_id);
            let to = to.into_iter().chain(self.duplicate_of(task)).chain(owner);
            let new = to.filter(|to| seen.insert(*to));
            had_it.extend(new.filter_map(|to| state.tasks.get(&to)));
            at += 1;
        }
        had_it
    }
}

/// Whether a pull request of the task merged, and stays. That of a replaced option does not.
fn merged(state: &State, task: &Task) -> bool {
    let mut prs = redesign::prs(state, task);
    prs.any(|record| record.state == LandingState::Merged) && !state.is_of_a_replaced_ruling(task)
}

/// No command prints the text of a dropped row, so the alert has its title.
fn named(state: &State, row: &Task) -> String {
    let of_goal = state.open_goal(row).map(|goal| format!(" of {goal}"));
    let (id, title) = (row.task_id, in_quotes(&row.title));
    format!("{id} ({title}{})", of_goal.unwrap_or_default())
}
