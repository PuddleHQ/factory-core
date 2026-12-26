//! What a person reads of the tasks that undo a replaced option (flow 2 §7.2). What needs
//! the decision waits for them, so it has to say how that wait ends, and what stays when
//! nobody undoes the option any more.

use super::{ADD_A_TASK, Batch, old_rulings};
use crate::decision::{Replaced, listed};
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Alert, AlertKind, LandingState, Subject, TaskState};
use crate::state::{LandingRecord, State, Task};
use std::collections::BTreeSet;

impl State {
    /// Those that have the undo of the option now, or did it: nobody went on with their work,
    /// and none was dropped.
    fn have_the_undo<'s>(&'s self, old: &'s Replaced) -> impl Iterator<Item = &'s Task> {
        let tasks = old.undone_by.iter().filter_map(|id| self.tasks.get(id));
        let tasks = tasks.filter(|it| self.successors(it).is_none());
        tasks.filter(|it| !matches!(it.state, TaskState::Dropped { .. }))
    }

    /// Whether the row worked for an option that another one replaced, and what comes to the
    /// integration branch for it now can stay there: a task that undoes the option has started
    /// already, or none does it any more.
    pub(crate) fn comes_after_the_undo(&self, row: &Task) -> bool {
        let is_to_come = |old: &Replaced| {
            let mut undo = self.have_the_undo(old).peekable();
            undo.peek().is_some() && undo.all(|it| it.state.is_unstarted())
        };
        self.is_of_a_replaced_ruling(row) && !self.replaced_rulings(row).any(is_to_come)
    }

    /// Why the task is no duplicate of any other one, when it undoes an option. A later
    /// replacement could take the work of the other one back. The work for the option would
    /// then be there again, with nobody to undo it.
    pub(super) fn keeps_the_undo(&self, task_id: TaskId) -> Option<String> {
        let option = old_rulings::in_words(self.undoes(task_id)?);
        Some(format!(
            "{task_id} undoes {option}, and no other task takes that over. Take back what is left \
             of it, and return `finish`, also when nothing is left"
        ))
    }

    /// How the wait for the task ends that the core made for an undo.
    pub(crate) fn how_it_ends(&self, task: &Task) -> String {
        let task_id = task.task_id;
        if task.state.is_terminal() {
            return format!(
                "{task_id} has ended, and somebody has to merge or close its open pull request on \
                 GitHub"
            );
        }
        let old = self.starts_no_new_run(task);
        let way_out = old.or_else(|| self.gives_the_undo_up(task_id));
        way_out.unwrap_or_default()
    }

    /// How a person ends the task, when it undoes an option, without its work.
    pub(crate) fn gives_the_undo_up(&self, task_id: TaskId) -> Option<String> {
        let option = old_rulings::in_words(self.undoes(task_id)?);
        let way_out = match self.can_drop(task_id) {
            Ok(()) => format!("`core task drop {task_id} --reason <text>` gives that up"),
            Err(refused) => format!(
                "Only a drop of {task_id} gives that up, and it is refused now: {}",
                refused.0
            ),
        };
        Some(format!("{task_id} undoes {option}. {way_out}"))
    }
}

/// The end of the text of each task that undoes the option. Tasks of that option can have
/// undone an older one in their turn.
pub(super) fn leave_nothing(state: &State, old: &Replaced) -> String {
    let rows = state.tasks.values().filter(|row| old.has(row));
    let undone = rows.filter_map(|row| state.undoes(row.task_id));
    let undone: BTreeSet<String> = undone.map(old_rulings::in_words).collect();
    let undone: Vec<String> = undone.into_iter().collect();
    let such_as = if undone.is_empty() {
        String::new()
    } else {
        format!(" Its tasks had to undo {}.", undone.join(", and "))
    };
    format!(
        "\n\nIf this brings back work for an option that was replaced before, take that back too, \
         until nothing of a replaced option is left.{such_as}"
    )
}

/// The alert on work for a replaced option that stays with nobody to undo it. It is there
/// for good, so each task and each pull request has one.
pub(crate) fn left_over(state: &State) -> Batch {
    let replaced = state.decisions.values().flat_map(|it| &it.replaced);
    let dropped = replaced.flat_map(|old| {
        let tasks = old.undone_by.iter().filter_map(|id| state.tasks.get(id));
        tasks.filter_map(|task| dropped(state, old, task))
    });
    let merged = state.landings.iter().filter_map(|it| merged(state, it));
    let is_new = |alert: &Alert| {
        let mut raised = state.alerts.iter().filter(|it| it.kind == alert.kind);
        raised.all(|it| it.subject != alert.subject)
    };
    let new = dropped.chain(merged).filter(is_new);
    new.map(EventBody::AlertRaised).collect()
}

/// For a task that was dropped before it undid the option. Not for one of a replaced ruling
/// itself: that replacement has provided for its work.
fn dropped(state: &State, old: &Replaced, task: &Task) -> Option<Alert> {
    let is_merged = |pr: &LandingRecord| pr.state == LandingState::Merged;
    if !matches!(task.state, TaskState::Dropped { .. })
        || state.is_of_a_replaced_ruling(task)
        || state.prs_of(task).any(is_merged)
    {
        return None;
    }
    let (task_id, option) = (task.task_id, old_rulings::in_words(old));
    let rest: Vec<TaskId> = state.have_the_undo(old).map(|it| it.task_id).collect();
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(" The rest of that work is with {}.", listed(rest.iter()))
    };
    Some(Alert {
        kind: AlertKind::OptionNotUndone,
        subject: Subject::Task { task_id },
        detail: format!(
            "{task_id} had to undo {option}. It was dropped, so no task does that now, and the \
             tasks of the option that applies now do not wait for it.{rest} If it still matters, \
             add a task for it: {ADD_A_TASK}"
        ),
    })
}

/// For a pull request that brought work for the option too late.
fn merged(state: &State, record: &LandingRecord) -> Option<Alert> {
    let task_id = record.task_id;
    let option = state
        .replaced_in_words(task_id)
        .filter(|_| record.merged_after_the_undo.is_some())?;
    Some(Alert {
        kind: AlertKind::OptionNotUndone,
        subject: Subject::Pr {
            pr: record.pr.clone(),
        },
        detail: format!(
            "{task_id} worked for {option}. This pull request merged when a task that undoes the \
             option had started already, or when none was left, so its work can stay on the \
             integration branch. If it is still there, add a task that takes it back: \
             {ADD_A_TASK}"
        ),
    })
}
