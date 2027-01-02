//! Flow 2 §6: a ruling is carried out in the pass that makes it.

use super::replace::Old;
use super::{Batch, redesign, undo};
use crate::decision::{
    CarriedBy, Decision, DecisionOption, DecisionSource, DecisionSubject, OptionRow, RowGoal,
    Ruling,
};
use crate::event::EventBody;
use crate::ids::{GoalId, ItemId, Tags, TaskId};
use crate::model::{Edge, Footprint, Priority, RulingRef, TaskKind, TaskSource};
use crate::payload::{DecisionCarried, TaskCreated};
use crate::state::{State, Task};
use std::collections::{BTreeMap, BTreeSet};

/// The rows of the first option in force that nothing carries yet, what carries it,
/// and the end of the task that they replace. The mark in the same batch keeps the
/// rule from doing it twice.
/// An option that replaced another one also gets the undo of that one and the copies of
/// what ran with it. The rows of the old one end after that, in [`super::old_rulings`].
pub(crate) fn rulings(state: &State) -> Batch {
    let mut decisions = state.decisions.values();
    let uncarried = decisions.find_map(|decision| {
        let ruling = decision.in_force()?;
        ruling.carried_by.is_none().then_some((decision, ruling))
    });
    let Some((decision, ruling)) = uncarried else {
        return Batch::new();
    };
    let mut ids = (state.next_task_id().0..).map(TaskId);
    let template = template(state, decision, ruling);
    let old = Old::of(state, decision);
    let revert = old.as_ref();
    let revert = revert.map_or_else(Vec::new, |old| old.undo(&template, &mut ids));
    let entries = entries(decision, ruling);
    let mut created = list(state, entries, &template, &mut ids);
    for (row, entry) in created.iter_mut().zip(entries) {
        (row.goal, row.covers) = goal_and_items(state, decision, entry);
    }
    // The plan is new, and what the undo can bring back is the same.
    if let Some(old) = decision.redesign_of().and_then(|of| state.undoes(of)) {
        let leave_nothing = undo::leave_nothing(state, old);
        for row in &mut created {
            row.text.push_str(&leave_nothing);
        }
    }
    let again = old.map_or_else(Vec::new, |old| old.copies(&mut ids));

    let tasks: Vec<TaskId> = created.iter().map(|row| row.task_id).collect();
    let first = tasks.first().copied();
    let replaced = first.map(|first| redesign::replaced(state, decision, first));
    let (to_do_again, copies): (Vec<_>, Vec<_>) = again.into_iter().unzip();
    let carried = DecisionCarried {
        decision_id: decision.asked.decision_id.clone(),
        ruling_no: ruling.ruling_no,
        option_id: ruling.option_id.clone(),
        carried_by: if tasks.is_empty() {
            CarriedBy::WorkOnly
        } else {
            CarriedBy::Tasks { tasks }
        },
        revert_tasks: revert.iter().map(|row| row.task_id).collect(),
        copies,
    };
    let rows = revert.into_iter().chain(created).chain(to_do_again);
    let mut out: Batch = rows.map(EventBody::TaskCreated).collect();
    out.push(EventBody::DecisionCarried(carried));
    out.extend(replaced.into_iter().flatten());
    out
}

/// The goal of each row of the option: that of the task which was made of it, or the one that
/// it would get now.
pub(crate) fn goals(
    state: &State,
    decision: &Decision,
    option: &DecisionOption,
) -> Vec<Option<GoalId>> {
    let replaced = decision.replaced.iter().map(|old| &old.ruling);
    let mut rulings = decision.ruling.iter().chain(replaced);
    // A draft from before the ruling can have other rows under the same id.
    let made = rulings
        .find(|ruling| ruling.option_id == option.id && entries(decision, ruling) == option.rows);
    let made = made.map_or(&[][..], Ruling::tasks);
    let goals = option.rows.iter().enumerate().map(|(place, entry)| {
        let task = made.get(place).and_then(|id| state.tasks.get(id));
        task.map_or_else(
            || goal_and_items(state, decision, entry).0,
            |task| task.goal,
        )
    });
    goals.collect()
}

fn entries<'s>(decision: &'s Decision, ruling: &Ruling) -> &'s [OptionRow] {
    let draft = decision.drafts.get(&ruling.draft_no);
    let option = draft.and_then(|draft| draft.entry.option(&ruling.option_id));
    option.map_or(&[], |option| &option.rows)
}

/// The task that the decision is about.
fn subject<'s>(state: &'s State, decision: &Decision) -> Option<&'s Task> {
    let DecisionSubject::Task { task_id } = decision.asked.subject.as_ref()?;
    state.tasks.get(task_id)
}

/// The task whose work the rows of a redesign go on with (J10).
fn original<'s>(state: &'s State, decision: &Decision) -> Option<&'s Task> {
    let is_redesign = decision.asked.source == DecisionSource::Redesign;
    subject(state, decision).filter(|_| is_redesign)
}

/// The goal that the row of the entry links: that of the original, or else the one that the
/// entry names. It is maintenance when that goal takes no tasks, when it is of another repo and
/// when nobody made it (F11-J39). In the goal of the subject the row covers what the subject
/// covers, so nobody plans those items a second time. One that only finds something out
/// delivers none of them.
fn goal_and_items(
    state: &State,
    decision: &Decision,
    entry: &OptionRow,
) -> (Option<GoalId>, Vec<ItemId>) {
    let named = || {
        let RowGoal::Goal(name) = &entry.goal else {
            return None;
        };
        let goal = state.goals.get(&name.parse().ok()?)?;
        (goal.is_open() && goal.repo == decision.asked.repo).then_some(goal.goal_id)
    };
    let goal = match original(state, decision) {
        Some(original) => state.open_goal(original),
        None => named(),
    };
    let same = subject(state, decision).filter(|it| goal.is_some() && it.goal == goal);
    let same = same.filter(|_| entry.kind != TaskKind::Research);
    (goal, same.map_or_else(Vec::new, |it| it.covers.clone()))
}

/// What each carried row gets (F2-J11, F2-J16, F2-J20). Its entry says the rest.
fn template(state: &State, decision: &Decision, ruling: &Ruling) -> TaskCreated {
    let id = &decision.asked.decision_id;
    let subject = subject(state, decision);
    let original = original(state, decision);

    let mut needs = vec![id.clone()];
    let mut rulings = vec![RulingRef {
        decision_id: id.clone(),
        ruling_no: ruling.ruling_no,
    }];
    if let Some(subject) = subject {
        needs.extend(subject.needs.iter().filter(|need| *need != id).cloned());
        let current = subject
            .rulings
            .iter()
            .filter(|old| state.ruling(old).is_some());
        rulings.extend(current.cloned());
    }
    let priority = match original {
        Some(original) => original.priority,
        None => priority(state, decision, subject),
    };
    TaskCreated {
        task_id: TaskId(0),
        repo: decision.asked.repo.clone(),
        title: String::new(),
        text: String::new(),
        kind: TaskKind::Worker,
        goal: None,
        priority,
        footprint: Footprint::default(),
        required_tags: Tags::new(),
        deps: Vec::new(),
        needs,
        source: TaskSource::Decision {
            decision_id: id.clone(),
            option_id: ruling.option_id.clone(),
        },
        fix_of: None,
        rulings,
        covers: Vec::new(),
        fault_of: original.and_then(|original| original.fault_of),
    }
}

/// One row for each entry of a list, as `template` in what the entry does not say.
pub(super) fn list(
    state: &State,
    entries: &[OptionRow],
    template: &TaskCreated,
    ids: &mut impl Iterator<Item = TaskId>,
) -> Vec<TaskCreated> {
    let ids: Vec<TaskId> = ids.take(entries.len()).collect();
    entries
        .iter()
        .zip(deps(state, entries, &ids))
        .map(|(entry, (task_id, deps))| TaskCreated {
            task_id,
            title: entry.name.clone(),
            text: entry.text.clone(),
            kind: match entry.kind {
                TaskKind::Research => TaskKind::Research,
                // The others name no pull request to repair, so no result of
                // them could be accepted.
                TaskKind::Worker | TaskKind::Fixer | TaskKind::Investigator => TaskKind::Worker,
            },
            footprint: entry.footprint.normalised(),
            required_tags: entry.required_tags.clone(),
            deps: deps.into_iter().map(Edge::done).collect(),
            ..template.clone()
        })
        .collect()
}

/// The highest among the rows that wait for the decision, else that of the row
/// that raised it, else P2.
pub(super) fn priority(state: &State, decision: &Decision, subject: Option<&Task>) -> Priority {
    let waiting = state.rows_that_need(&decision.asked.decision_id);
    let unstarted = waiting.filter(|row| row.state.is_unstarted());
    let highest = unstarted.map(|row| row.priority).min();
    let raiser = || {
        let job = state.jobs.get(&decision.asked.raised_by?.job_id)?;
        state.task_of(job)
    };
    highest
        .or_else(|| Some(subject.or_else(raiser)?.priority))
        .unwrap_or(Priority::P2)
}

/// The id of each entry's row, and what the row waits for: a `key` of the list,
/// or else a task. A dep that names neither is left out. Row by row, so is a dep
/// that leads back to its own row, or the rows of that circle would never start.
fn deps(
    state: &State,
    entries: &[OptionRow],
    ids: &[TaskId],
) -> BTreeMap<TaskId, BTreeSet<TaskId>> {
    let numbered = || entries.iter().zip(ids.iter().copied());
    let named = |dep: &String| {
        let row = numbered().find(|(entry, _)| entry.key == *dep);
        let task = || dep.parse().ok().filter(|id| state.tasks.contains_key(id));
        row.map(|(_, task_id)| task_id).or_else(task)
    };
    let mut deps = BTreeMap::new();
    let mut waiters: BTreeMap<TaskId, BTreeSet<TaskId>> = BTreeMap::new();
    for (entry, task_id) in numbered() {
        let of_row: BTreeSet<TaskId> = entry.deps.iter().filter_map(named).collect();
        for dep in &of_row {
            waiters.entry(*dep).or_default().insert(task_id);
        }
        deps.insert(task_id, of_row);
    }
    for (task_id, of_row) in &mut deps {
        let behind = all_behind(&waiters, *task_id);
        for dep in of_row.extract_if(.., |dep| behind.contains(dep)) {
            waiters.entry(dep).or_default().remove(task_id);
        }
    }
    deps
}

/// Every row that waits for `task_id`, through any number of others. The row
/// itself is one of them when it waits for itself.
fn all_behind(waiters: &BTreeMap<TaskId, BTreeSet<TaskId>>, task_id: TaskId) -> BTreeSet<TaskId> {
    let mut behind = BTreeSet::new();
    let mut open = vec![task_id];
    while let Some(next) = open.pop() {
        let direct = waiters.get(&next).into_iter().flatten();
        open.extend(direct.filter(|row| behind.insert(**row)));
    }
    behind
}
