//! What a person reads of the tasks that undo a replaced option (flow 2 §7.2). What needs
//! the decision waits for them, so it has to say how that wait ends, and what stays when
//! nobody undoes the option any more.

use super::{ADD_A_TASK, Batch, duplicates, old_rulings};
use crate::decision::{Replaced, listed};
use crate::event::EventBody;
use crate::ids::TaskId;
use crate::model::{Alert, AlertKind, LandingState, Subject, TaskState};
use crate::state::{LandingRecord, State, Task};
use std::collections::BTreeSet;

impl State {
    /// The merge that brought work of the row to the integration branch, when that work stays
    /// there as the board stands. This says what became of the work, and the state of the row
    /// does not: a dropped row can have merged, and the undo of a replaced option takes back
    /// what a row did that is `done`. It misses what merged too late for it, and it takes
    /// nothing back when it was given up.
    pub(crate) fn merge_that_stays<'s>(&'s self, row: &'s Task) -> Option<&'s LandingRecord> {
        let mut merged = self
            .prs_of(row)
            .filter(|it| it.state == LandingState::Merged);
        merged.find(|it| {
            let mut old = self.replaced_rulings(row);
            old.all(|old| it.too_late_for.contains(&old.decision_id) || self.is_given_up(old))
        })
    }

    /// Whether nobody undoes the option, and nobody did a part of that.
    fn is_given_up(&self, old: &Replaced) -> bool {
        let mut tasks = old.undone_by.iter().filter_map(|id| self.tasks.get(id));
        tasks.all(|it| {
            let is_with_others = self.successors(it).is_some();
            (is_with_others || is_dropped(it)) && self.merge_that_stays(it).is_none()
        })
    }

    /// Those that have the undo of the option now, or did it: nobody went on with their work,
    /// and none was dropped without it. A task undoes only what was replaced before it, so
    /// this comes to an end.
    fn have_the_undo<'s>(&'s self, old: &'s Replaced) -> impl Iterator<Item = &'s Task> {
        let tasks = old.undone_by.iter().filter_map(|id| self.tasks.get(id));
        let tasks = tasks.filter(|it| self.successors(it).is_none());
        tasks.filter(|it| !is_dropped(it) || self.merge_that_stays(it).is_some())
    }

    /// The replaced options that the row worked for, and whose undo misses what comes to the
    /// integration branch for it now: a task that undoes the option has started already, or
    /// none does it any more. One with a pull request can end without a new run, because
    /// somebody merges that. The core can still open it, also after a refusal of GitHub. A
    /// blocked one ends so with the last that it had, also after a close: somebody can open
    /// that again. One that merged into another branch ends nothing.
    pub(crate) fn too_late_for<'s>(&'s self, row: &'s Task) -> impl Iterator<Item = &'s Replaced> {
        self.replaced_rulings(row).filter(|old| {
            let mut undo = self.have_the_undo(old).peekable();
            let has_run = |it: &Task| {
                let is_blocked = matches!(it.state, TaskState::Blocked { .. });
                let last = self.prs_of(it).last();
                let last = last.filter(|pr| pr.state != LandingState::MergedElsewhere);
                let is_its_own = |pr: &LandingRecord| is_blocked || it.prs.contains(&pr.pr);
                let can_end = it.pr_intent.is_some() || last.is_some_and(is_its_own);
                !it.state.is_unstarted() || can_end
            };
            undo.peek().is_none() || undo.any(has_run)
        })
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

/// Whether another task has the undo of the dropped one: another option replaced the one that
/// the task was for or ran with, and that replacement has provided for its work.
pub(super) fn is_with_another(state: &State, task_id: TaskId) -> bool {
    let task = state.tasks.get(&task_id);
    let to = task.and_then(|task| state.successors(task));
    let mut undo = state.undoes(task_id).into_iter();
    to.is_some_and(|(to, _)| undo.any(|old| to.iter().any(|it| old.undone_by.contains(it))))
}

pub(super) fn is_dropped(row: &Task) -> bool {
    matches!(row.state, TaskState::Dropped { .. })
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

/// For a task that was dropped while it had to undo the option. Work of it can have merged
/// before that, and nobody then knows whether something of the option is left.
fn dropped(state: &State, old: &Replaced, task: &Task) -> Option<Alert> {
    if !is_dropped(task) || is_with_another(state, task.task_id) {
        return None;
    }
    let (task_id, option) = (task.task_id, old_rulings::in_words(old));
    let merged = state.merge_that_stays(task);
    let merged = merged.map_or_else(String::new, |it| format!(" after {} merged", it.pr));
    let rest = state.have_the_undo(old).filter(|it| !is_dropped(it));
    let rest: Vec<TaskId> = rest.map(|it| it.task_id).collect();
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(" The rest of that work is with {}.", listed(rest.iter()))
    };
    let same = duplicates::lost_with(state, task).map_or_else(String::new, |rows| {
        format!(" No task does the work of these either, which ended as duplicates: {rows}.")
    });
    Some(Alert {
        kind: AlertKind::OptionNotUndone,
        subject: Subject::Task { task_id },
        detail: format!(
            "{task_id} had to undo {option}. It was dropped{merged}, so no task does that now, and \
             the tasks of the option that applies now do not wait for it.{rest}{same} If it still \
             matters, add a task for it: {ADD_A_TASK}"
        ),
    })
}

/// For a pull request that brought work for an option too late. The tasks that need the
/// decision do not wait for that work, also when the undo of another option still finds it.
fn merged(state: &State, record: &LandingRecord) -> Option<Alert> {
    let decisions = &record.too_late_for;
    let task_id = record.task_id;
    let row = state
        .tasks
        .get(&task_id)
        .filter(|_| !decisions.is_empty())?;
    let is_late = |old: &&Replaced| decisions.contains(&old.decision_id);
    let (late, other): (Vec<_>, Vec<_>) = state.replaced_rulings(row).partition(is_late);
    let options: BTreeSet<String> = late.into_iter().map(old_rulings::in_words).collect();
    let options = Vec::from_iter(options).join(", and ");

    let needs_one = |it: &&Task| {
        let mut needed = it.needs.iter().filter_map(|id| state.needed_decision(id));
        needed.any(|decision| decisions.contains(&decision.asked.decision_id))
    };
    let runs = state
        .tasks
        .values()
        .filter(|it| it.state == TaskState::Running);
    let runs = runs.filter(|it| it.fix_of.is_none() && state.unwanted(it).is_none());
    let started: Vec<TaskId> = runs.filter(needs_one).map(|it| it.task_id).collect();
    let started = if started.is_empty() {
        String::new()
    } else {
        let (decisions, started) = (listed(decisions.iter()), listed(started.iter()));
        format!(" These tasks need {decisions} and have started: {started}.")
    };

    let to_come = other.into_iter().flat_map(|old| state.have_the_undo(old));
    let to_come: BTreeSet<TaskId> = to_come.map(|it| it.task_id).collect();
    let to_come = if to_come.is_empty() {
        String::new()
    } else {
        let to_come = listed(to_come.iter());
        format!(" {task_id} worked for another option too, so wait first for its undo: {to_come}.")
    };
    Some(Alert {
        kind: AlertKind::OptionNotUndone,
        subject: Subject::Pr {
            pr: record.pr.clone(),
        },
        detail: format!(
            "{task_id} worked for {options}. This pull request merged when a task that undoes the \
             option had started already, or when none was left, so its work can stay on the \
             integration branch.{started}{to_come} If that work is still there, add a task that \
             takes it back: {ADD_A_TASK}"
        ),
    })
}
